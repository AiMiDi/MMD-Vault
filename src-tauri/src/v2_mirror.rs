use crate::api_types::SyncPushRequest;
use crate::service::{ApiError, AppState};
use crate::sync_client::{
    apply_remote_auth, detect_cloudflare_access_block,
    hydrate_single_commit_from_remote_with_auth,
    hydrate_single_commit_from_remote_with_auth_opt, is_cf_access_url, preview_utf8,
    push_version_to_nas, RemoteAuthHeaders,
};
use crate::v2_preview3d::is_valid_blake3_hex;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path as FsPath, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex as AsyncMutex, Semaphore};
use tokio::task::JoinSet;
use uuid::Uuid;
use vault_core::{
    is_valid_skill_slug, CasStore, CatalogDeltaSummary, CommitSyncState,
    CreatePlaceholderCommitInput, EdgeMirrorConfig, EdgeMirrorMode, EdgeMirrorState, LayoutKind,
    MirrorLogEntry, PendingCommitFileRecord, PlaceholderFileInput, PlaceholderProgressUpdate,
    RemoteStubCommitInput, SkillFileInput, SkillPushStatus, UpdateVariantInput,
    UpsertSkillRevisionInput,
};
use zip::ZipArchive;

const EDGE_MIRROR_PREFS_KEY: &str = "edge_mirror_prefs";
const MAX_LOG_ENTRIES: usize = 120;
const MAX_KNOWN_MIRROR_NODES: usize = 64;
const KNOWN_NODE_ONLINE_WINDOW_SECS: i64 = 15 * 60;
const PROXY_CHECKIN_INTERVAL: Duration = Duration::from_secs(5 * 60);
const SKILL_PULL_BUNDLE_MAX_HASHES: usize = 1024;
const SKILL_PULL_BUNDLE_MAX_RAW_BYTES: u64 = 24 * 1024 * 1024;
const SKILL_PULL_BUNDLE_MAX_ZIP_BYTES: u64 = 40 * 1024 * 1024;
const SKILL_PULL_BUNDLE_MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
const SKILL_PULL_BUNDLE_MAX_TOTAL_EXTRACTED_BYTES: u64 = 36 * 1024 * 1024;
const SKILL_PULL_FALLBACK_MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const SKILL_PULL_FALLBACK_CONCURRENCY: usize = 8;
const GLB_PREVIEW_PULL_CONCURRENCY: usize = 6;
const REF_PULL_BUNDLE_MAX_HASHES: usize = 1024;
const REF_PULL_BUNDLE_MAX_RAW_BYTES: u64 = 48 * 1024 * 1024;
const REF_PULL_BUNDLE_MAX_ZIP_BYTES: u64 = 64 * 1024 * 1024;
const REF_PULL_BUNDLE_MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const REF_PULL_BUNDLE_MAX_TOTAL_EXTRACTED_BYTES: u64 = 64 * 1024 * 1024;
const REF_PULL_FALLBACK_MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const REF_PULL_FALLBACK_CONCURRENCY: usize = 6;
const PROXY_BLOB_CACHE_MAX_BYTES: u64 = 32 * 1024 * 1024;

// -----------------------------------------------------------------------------
// Runtime State & Scheduler
// -----------------------------------------------------------------------------

pub struct EdgeMirrorRuntime {
    sync_lock: AsyncMutex<()>,
    running: AtomicBool,
    last_check: Mutex<Option<Instant>>,
    hydrate_locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    last_proxy_checkin: Mutex<HashMap<String, Instant>>,
}

impl Default for EdgeMirrorRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl EdgeMirrorRuntime {
    pub fn new() -> Self {
        Self {
            sync_lock: AsyncMutex::new(()),
            running: AtomicBool::new(false),
            last_check: Mutex::new(None),
            hydrate_locks: Mutex::new(HashMap::new()),
            last_proxy_checkin: Mutex::new(HashMap::new()),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Returns a per-commit singleflight async mutex so concurrent manual / on-demand
    /// hydration requests for the same commit share one download instead of duplicating work.
    pub fn commit_hydrate_lock(&self, commit_id: &str) -> Arc<AsyncMutex<()>> {
        let key = commit_id.trim().to_string();
        let mut map = self
            .hydrate_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if map.len() > 128 {
            map.retain(|_, v| Arc::strong_count(v) > 1);
        }
        Arc::clone(
            map.entry(key)
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }
}

// -----------------------------------------------------------------------------
// Extended Mirror Preferences & HTTP DTOs (100% Parity with collabApi & mvault.py)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncedSkillBaseline {
    #[serde(default)]
    revision_no: u64,
    #[serde(default)]
    content_hash: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EdgeMirrorPrefs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upload_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sync_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pinned_characters: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skill_sync_targets: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pinned_targets: Vec<serde_json::Value>,
    /// Optional Cloudflare Access Service Token headers (fallback: `AppSettings.extra`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cf_access_client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cf_access_client_secret: Option<String>,
    /// Per-remote-URL last-synced skill baseline (`normalized_remote_url -> slug -> baseline`)
    /// so bidirectional sync never overwrites newer Primary NAS skills with stale Edge copies.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    synced_skill_baselines: HashMap<String, HashMap<String, SyncedSkillBaseline>>,
    /// Cluster registry of known mirror/desktop nodes that have checked in or synced with this node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    known_nodes: Vec<KnownMirrorNodeRecord>,
    /// Normalized remote URL keys for which a full `includeAllReferences=true`
    /// catalog backfill has completed against a v0.4.1+ server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    references_backfilled_remotes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownMirrorNodeRecord {
    pub node_id: String,
    pub node_name: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub last_seen_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_placeholders: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownMirrorNode {
    pub node_id: String,
    pub node_name: String,
    pub mode: String,
    pub platform: String,
    pub arch: String,
    pub version: String,
    pub last_seen_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_placeholders: Option<u64>,
    pub online: bool,
    pub is_self: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorNodeCheckinRequest {
    pub node_id: String,
    pub node_name: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub last_sync_at: Option<String>,
    #[serde(default)]
    pub last_action: Option<String>,
    #[serde(default)]
    pub cache_bytes: Option<u64>,
    #[serde(default)]
    pub pending_placeholders: Option<u64>,
}

#[derive(Debug, Clone)]
struct LocalNodeIdentity {
    node_id: String,
    node_name: String,
    mode: String,
    platform: String,
    arch: String,
    version: String,
}

struct MirrorTempFileGuard(PathBuf);

impl Drop for MirrorTempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn current_node_version_label() -> String {
    format!(
        "{} ({})",
        env!("CARGO_PKG_VERSION"),
        crate::desktop_updater::current_build_commit_short()
    )
}

fn edge_mirror_mode_str(mode: EdgeMirrorMode) -> String {
    serde_json::to_value(mode)
        .ok()
        .and_then(|v| v.as_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| "standalone".to_string())
}

fn build_local_node_identity(cfg: &EdgeMirrorConfig) -> LocalNodeIdentity {
    LocalNodeIdentity {
        node_id: cfg.node_id.trim().to_string(),
        node_name: cfg.node_name.trim().to_string(),
        mode: edge_mirror_mode_str(cfg.mode),
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        version: current_node_version_label(),
    }
}

fn apply_node_identity_headers(
    mut req: reqwest::RequestBuilder,
    node: &LocalNodeIdentity,
) -> reqwest::RequestBuilder {
    if !node.node_id.is_empty() && node.node_id.len() <= 128 {
        if let Ok(val) = reqwest::header::HeaderValue::from_str(&urlencoded(&node.node_id)) {
            req = req.header("x-vault-node-id", val);
        }
    }
    if !node.node_name.is_empty() && node.node_name.len() <= 128 {
        if let Ok(val) = reqwest::header::HeaderValue::from_str(&urlencoded(&node.node_name)) {
            req = req.header("x-vault-node-name", val);
        }
    }
    if !node.mode.is_empty() {
        if let Ok(val) = reqwest::header::HeaderValue::from_str(&urlencoded(&node.mode)) {
            req = req.header("x-vault-node-mode", val);
        }
    }
    if !node.platform.is_empty() {
        if let Ok(val) = reqwest::header::HeaderValue::from_str(&urlencoded(&node.platform)) {
            req = req.header("x-vault-node-platform", val);
        }
    }
    if !node.arch.is_empty() {
        if let Ok(val) = reqwest::header::HeaderValue::from_str(&urlencoded(&node.arch)) {
            req = req.header("x-vault-node-arch", val);
        }
    }
    req
}

fn sanitize_node_field(raw: &str, max_chars: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > max_chars
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn extract_node_identity_from_headers(
    headers: &HeaderMap,
    action: &str,
) -> Option<KnownMirrorNodeRecord> {
    let read_hdr = |key: &str| -> Option<String> {
        headers
            .get(key)
            .and_then(|v| v.to_str().ok())
            .map(decode_percent_once_lossy)
            .and_then(|s| sanitize_node_field(&s, 128))
    };
    let node_id = read_hdr("x-vault-node-id")?;
    let node_name = read_hdr("x-vault-node-name").unwrap_or_else(|| node_id.clone());
    Some(KnownMirrorNodeRecord {
        node_id,
        node_name,
        mode: read_hdr("x-vault-node-mode").unwrap_or_default(),
        platform: read_hdr("x-vault-node-platform").unwrap_or_default(),
        arch: read_hdr("x-vault-node-arch").unwrap_or_default(),
        version: String::new(),
        last_seen_at: Utc::now().to_rfc3339(),
        last_sync_at: None,
        last_action: Some(action.to_string()),
        cache_bytes: None,
        pending_placeholders: None,
    })
}

fn is_node_online(last_seen_at: &str) -> bool {
    let Ok(dt) = chrono::DateTime::parse_from_rfc3339(last_seen_at.trim()) else {
        return false;
    };
    let elapsed = Utc::now().signed_duration_since(dt.with_timezone(&Utc));
    elapsed <= chrono::Duration::seconds(KNOWN_NODE_ONLINE_WINDOW_SECS)
}

fn upsert_known_mirror_node(
    engine: &vault_core::VaultEngine,
    incoming: KnownMirrorNodeRecord,
) -> bool {
    let Some(node_id) = sanitize_node_field(&incoming.node_id, 128) else {
        return false;
    };
    let Some(node_name) = sanitize_node_field(&incoming.node_name, 128) else {
        return false;
    };
    let cfg = match engine.get_edge_mirror_config() {
        Ok(c) => c,
        Err(_) => return false,
    };
    if !cfg.node_id.trim().is_empty() && cfg.node_id.trim() == node_id {
        return false;
    }

    let now_str = if incoming.last_seen_at.trim().is_empty() {
        Utc::now().to_rfc3339()
    } else {
        incoming.last_seen_at.trim().to_string()
    };

    let mut prefs = load_mirror_prefs(engine);
    if let Some(existing) = prefs.known_nodes.iter_mut().find(|n| n.node_id == node_id) {
        existing.node_name = node_name;
        if let Some(m) = sanitize_node_field(&incoming.mode, 64) {
            existing.mode = m;
        }
        if let Some(p) = sanitize_node_field(&incoming.platform, 64) {
            existing.platform = p;
        }
        if let Some(a) = sanitize_node_field(&incoming.arch, 64) {
            existing.arch = a;
        }
        if let Some(v) = sanitize_node_field(&incoming.version, 64) {
            existing.version = v;
        }
        existing.last_seen_at = now_str;
        if let Some(ls) = incoming
            .last_sync_at
            .as_deref()
            .and_then(|s| sanitize_node_field(s, 64))
        {
            existing.last_sync_at = Some(ls);
        }
        if let Some(act) = incoming
            .last_action
            .as_deref()
            .and_then(|s| sanitize_node_field(s, 128))
        {
            existing.last_action = Some(act);
        }
        if incoming.cache_bytes.is_some() {
            existing.cache_bytes = incoming.cache_bytes;
        }
        if incoming.pending_placeholders.is_some() {
            existing.pending_placeholders = incoming.pending_placeholders;
        }
    } else {
        prefs.known_nodes.push(KnownMirrorNodeRecord {
            node_id,
            node_name,
            mode: sanitize_node_field(&incoming.mode, 64).unwrap_or_default(),
            platform: sanitize_node_field(&incoming.platform, 64).unwrap_or_default(),
            arch: sanitize_node_field(&incoming.arch, 64).unwrap_or_default(),
            version: sanitize_node_field(&incoming.version, 64).unwrap_or_default(),
            last_seen_at: now_str,
            last_sync_at: incoming
                .last_sync_at
                .as_deref()
                .and_then(|s| sanitize_node_field(s, 64)),
            last_action: incoming
                .last_action
                .as_deref()
                .and_then(|s| sanitize_node_field(s, 128)),
            cache_bytes: incoming.cache_bytes,
            pending_placeholders: incoming.pending_placeholders,
        });
    }

    prefs
        .known_nodes
        .sort_by(|a, b| b.last_seen_at.cmp(&a.last_seen_at).then_with(|| a.node_id.cmp(&b.node_id)));
    prefs.known_nodes.truncate(MAX_KNOWN_MIRROR_NODES);
    save_mirror_prefs(engine, &prefs);
    true
}

fn build_known_nodes_list(
    cfg: &EdgeMirrorConfig,
    ms: &EdgeMirrorState,
    prefs: &EdgeMirrorPrefs,
    cache_bytes: u64,
    pending_placeholders: u64,
) -> Vec<KnownMirrorNode> {
    let self_id = cfg.node_id.trim().to_string();
    let mut result = Vec::with_capacity(1 + prefs.known_nodes.len());
    result.push(KnownMirrorNode {
        node_id: self_id.clone(),
        node_name: cfg.node_name.trim().to_string(),
        mode: edge_mirror_mode_str(cfg.mode),
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        version: current_node_version_label(),
        last_seen_at: Utc::now().to_rfc3339(),
        last_sync_at: ms.last_sync_at.clone(),
        last_action: Some("self".to_string()),
        cache_bytes: Some(cache_bytes),
        pending_placeholders: Some(pending_placeholders),
        online: true,
        is_self: true,
    });

    let mut peers: Vec<KnownMirrorNode> = prefs
        .known_nodes
        .iter()
        .filter(|n| n.node_id.trim() != self_id && !n.node_id.trim().is_empty())
        .map(|n| KnownMirrorNode {
            node_id: n.node_id.clone(),
            node_name: n.node_name.clone(),
            mode: if n.mode.trim().is_empty() {
                "edge".to_string()
            } else {
                n.mode.clone()
            },
            platform: n.platform.clone(),
            arch: n.arch.clone(),
            version: n.version.clone(),
            last_seen_at: n.last_seen_at.clone(),
            last_sync_at: n.last_sync_at.clone(),
            last_action: n.last_action.clone(),
            cache_bytes: n.cache_bytes,
            pending_placeholders: n.pending_placeholders,
            online: is_node_online(&n.last_seen_at),
            is_self: false,
        })
        .collect();
    peers.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
            .then_with(|| a.node_id.cmp(&b.node_id))
    });
    result.extend(peers);
    result
}

async fn send_node_checkin_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    last_action: &str,
) -> bool {
    let st = Arc::clone(state);
    let action_owned = last_action.to_string();
    let payload_opt = run_blocking(move || {
        let engine = st.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let ms = engine.get_edge_mirror_state()?;
        let pending_placeholders = engine
            .list_placeholder_commits()
            .map(|v| v.len() as u64)
            .unwrap_or(0);
        let cache_bytes = vault_core::compute_storage_stats_db_part(engine.db())
            .map(|s| s.compressed_payload_bytes)
            .unwrap_or(0);
        let node = build_local_node_identity(&cfg);
        if node.node_id.is_empty() || node.node_name.is_empty() {
            return Ok(None);
        }
        Ok(Some((
            node.clone(),
            serde_json::json!({
                "nodeId": node.node_id,
                "nodeName": node.node_name,
                "mode": node.mode,
                "platform": node.platform,
                "arch": node.arch,
                "version": node.version,
                "lastSyncAt": ms.last_sync_at,
                "lastAction": action_owned,
                "cacheBytes": cache_bytes,
                "pendingPlaceholders": pending_placeholders,
            }),
        )))
    })
    .await
    .ok()
    .flatten();

    let Some((node, payload)) = payload_opt else {
        return false;
    };
    let req = apply_node_identity_headers(
        apply_mirror_auth(
            client
                .post(format!("{remote_url}/api/v2/mirror/nodes/checkin"))
                .timeout(Duration::from_secs(6))
                .json(&payload),
            auth,
        ),
        &node,
    );
    match req.send().await {
        Ok(resp) => resp.status().is_success() && !is_cf_access_url(resp.url().as_str()),
        Err(_) => false,
    }
}

fn should_trigger_proxy_checkin(
    runtime_mode: &str,
    status_ok: bool,
    clean_path: &str,
    is_html: bool,
    final_is_cf_url: bool,
) -> bool {
    runtime_mode == "desktop"
        && status_ok
        && !is_html
        && !final_is_cf_url
        && !matches!(
            clean_path,
            "api/health"
                | "api/v2/capabilities"
                | "api/auth/status"
                | "api/auth/logout"
                | "api/v2/mirror/nodes/checkin"
        )
}

/// Reads the mirror remote URL, token, and Cloudflare Access Service Token values
/// (falling back to `AppSettings.extra` only when absent in `EdgeMirrorPrefs`).
pub(crate) fn load_mirror_remote_auth(
    state: &AppState,
) -> (String, Option<String>, Option<String>, Option<String>) {
    let settings_extra = state.get_settings().ok().map(|s| s.extra);
    let Ok(engine) = state.lock_engine() else {
        return (String::new(), None, None, None);
    };
    let cfg = engine.get_edge_mirror_config().unwrap_or_default();
    let prefs = load_mirror_prefs(&engine);
    let remote_token = {
        let t = cfg.remote_token.trim();
        if t.is_empty() { None } else { Some(t.to_string()) }
    };
    let cf_id = prefs
        .cf_access_client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            settings_extra
                .as_ref()
                .and_then(|m| m.get("cfAccessClientId"))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });
    let cf_secret = prefs
        .cf_access_client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("****"))
        .map(ToOwned::to_owned)
        .or_else(|| {
            settings_extra
                .as_ref()
                .and_then(|m| m.get("cfAccessClientSecret"))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !s.starts_with("****"))
                .map(ToOwned::to_owned)
        });
    (cfg.remote_url, remote_token, cf_id, cf_secret)
}

fn resolve_effective_mirror_remote_url(
    cfg: &EdgeMirrorConfig,
    settings: Option<&vault_core::AppSettings>,
) -> String {
    let cfg_url = cfg.remote_url.trim().trim_end_matches('/');
    if !cfg_url.is_empty() {
        return cfg_url.to_string();
    }
    settings
        .map(|s| s.remote_vault_url.trim().trim_end_matches('/').to_string())
        .unwrap_or_default()
}

fn resolve_mirror_auth_headers(
    state: &AppState,
    cfg: &EdgeMirrorConfig,
    prefs: &EdgeMirrorPrefs,
    settings: Option<&vault_core::AppSettings>,
    effective_remote_url: &str,
) -> RemoteAuthHeaders {
    let api_token = {
        let t = cfg.remote_token.trim();
        if !t.is_empty() {
            Some(t.to_string())
        } else {
            settings
                .map(|s| s.remote_api_token.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        }
    };
    let settings_extra = settings.map(|s| &s.extra);
    let cf_access_client_id = prefs
        .cf_access_client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            settings_extra
                .and_then(|m| m.get("cfAccessClientId"))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });
    let cf_access_client_secret = prefs
        .cf_access_client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("****"))
        .map(ToOwned::to_owned)
        .or_else(|| {
            settings_extra
                .and_then(|m| m.get("cfAccessClientSecret"))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !s.starts_with("****"))
                .map(ToOwned::to_owned)
        });
    let session_cookie = if effective_remote_url.is_empty() {
        None
    } else {
        state.get_remote_session_cookie(effective_remote_url)
    };
    RemoteAuthHeaders {
        api_token,
        cf_access_client_id,
        cf_access_client_secret,
        session_cookie,
    }
}

/// Resolves the effective remote NAS base URL, unified auth headers (including
/// `remote_api_token`, mirror token, `CF-Access-*`, and desktop `mv_session` cookie),
/// and local node label for tool/plugin bundle synchronization.
pub(crate) fn resolve_remote_tool_endpoint(
    state: &AppState,
) -> (String, RemoteAuthHeaders, String) {
    let settings = state.get_settings().ok();
    let (cfg, prefs) = match state.lock_engine() {
        Ok(engine) => {
            let cfg = engine.get_edge_mirror_config().unwrap_or_default();
            let prefs = load_mirror_prefs(&engine);
            (cfg, prefs)
        }
        Err(_) => (EdgeMirrorConfig::default(), EdgeMirrorPrefs::default()),
    };
    let effective_url = resolve_effective_mirror_remote_url(&cfg, settings.as_ref());
    let auth = resolve_mirror_auth_headers(
        state,
        &cfg,
        &prefs,
        settings.as_ref(),
        &effective_url,
    );
    let node_label = if !cfg.node_name.trim().is_empty() {
        cfg.node_name.trim().to_string()
    } else if !cfg.node_id.trim().is_empty() {
        cfg.node_id.trim().to_string()
    } else {
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "desktop".to_string())
    };
    (effective_url, auth, node_label)
}

fn normalize_remote_key(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn validate_mirror_remote_url(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_http_scheme = lower.starts_with("http://") || lower.starts_with("https://");
    let has_host = trimmed
        .split_once("://")
        .map(|(_, rest)| {
            let host = rest.split('/').next().unwrap_or("").trim();
            !host.is_empty() && !host.chars().any(char::is_whitespace)
        })
        .unwrap_or(false);
    if !has_http_scheme || !has_host {
        return Err(ApiError::bad_request_code(
            "INVALID_REMOTE_URL",
            format!("远端节点地址 (remoteUrl) 必须以 http:// 或 https:// 开头并包含有效主机名: '{trimmed}'"),
        ));
    }
    Ok(trimmed.to_string())
}

fn current_server_port() -> u16 {
    std::env::var("MODEL_VAULT_PORT")
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(crate::http_server::DEFAULT_API_PORT)
}

fn is_self_sync_url(url: &str, self_port: u16) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let (scheme, rest) = match trimmed.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => return false,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let default_port = if scheme == "https" { 443 } else { 80 };
    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        match after_bracket.split_once(']') {
            Some((ipv6, tail)) => {
                let p = tail
                    .strip_prefix(':')
                    .and_then(|ps| ps.parse::<u16>().ok())
                    .unwrap_or(default_port);
                (ipv6.to_ascii_lowercase(), p)
            }
            None => return false,
        }
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        if let Ok(p) = ps.parse::<u16>() {
            (h.to_ascii_lowercase(), p)
        } else {
            (authority.to_ascii_lowercase(), default_port)
        }
    } else {
        (authority.to_ascii_lowercase(), default_port)
    };
    let is_loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "0.0.0.0");
    is_loopback && port == self_port
}

fn check_docker_self_sync_guard(state: &AppState, remote_url: &str, enabled: bool) -> Result<(), ApiError> {
    if state.runtime_mode() == "docker" && enabled && is_self_sync_url(remote_url, current_server_port()) {
        return Err(ApiError::bad_request_code(
            "SELF_SYNC_BLOCKED",
            "检测到服务端自身回环同步地址：远端 NAS 容器不能将 mirror remoteUrl 指向自身的 localhost/127.0.0.1 端口。",
        ));
    }
    Ok(())
}

fn resolve_effective_pinned_targets(
    engine: &vault_core::VaultEngine,
    cfg: &EdgeMirrorConfig,
    prefs: &EdgeMirrorPrefs,
) -> (Vec<String>, Vec<String>) {
    let mut pinned_assets: HashSet<String> = cfg
        .pinned_asset_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let mut pinned_branches: HashSet<String> = cfg
        .pinned_branches
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let mut pinned_chars: HashSet<String> = prefs
        .pinned_characters
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    for target in &prefs.pinned_targets {
        if let Some(obj) = target.as_object() {
            let kind = obj
                .get("kind")
                .or_else(|| obj.get("type"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if let Some(ch) = obj
                .get("characterName")
                .or_else(|| obj.get("character"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pinned_chars.insert(ch.to_lowercase());
            }
            if kind == "character" {
                if let Some(val) = obj
                    .get("value")
                    .or_else(|| obj.get("target"))
                    .or_else(|| obj.get("name"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    pinned_chars.insert(val.to_lowercase());
                }
            }
            let asset_id_opt = obj
                .get("assetId")
                .or_else(|| if kind == "asset" { obj.get("value").or_else(|| obj.get("target")) } else { None })
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let branch_opt = obj
                .get("branchName")
                .or_else(|| obj.get("branch"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match (asset_id_opt, branch_opt) {
                (Some(aid), Some(br)) => {
                    pinned_branches.insert(format!("{aid}:{br}"));
                }
                (Some(aid), None) => {
                    pinned_assets.insert(aid.to_string());
                }
                (None, Some(br)) if br.contains(':') => {
                    pinned_branches.insert(br.to_string());
                }
                _ => {
                    if kind == "branch" {
                        if let Some(val) = obj
                            .get("value")
                            .or_else(|| obj.get("target"))
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| s.contains(':'))
                        {
                            pinned_branches.insert(val.to_string());
                        }
                    }
                }
            }
        }
    }

    if !pinned_chars.is_empty() {
        if let Ok(tree) = engine.get_library_tree() {
            for ch in tree.characters {
                if pinned_chars.contains(&ch.name.trim().to_lowercase()) {
                    for sk in ch.skins {
                        for var in sk.variants {
                            pinned_assets.insert(var.id.clone());
                            if let Ok((aid, _)) = engine.db().resolve_asset_ids(&var.id) {
                                pinned_assets.insert(aid);
                            }
                        }
                    }
                }
            }
        }
    }

    // Also resolve any variant_id <-> asset_id aliases in pinned_assets so DB filters match both
    let snapshot: Vec<String> = pinned_assets.iter().cloned().collect();
    for id in snapshot {
        if let Ok((aid, vid_opt)) = engine.db().resolve_asset_ids(&id) {
            pinned_assets.insert(aid);
            if let Some(vid) = vid_opt {
                pinned_assets.insert(vid);
            }
        }
    }

    (
        pinned_assets.into_iter().collect(),
        pinned_branches.into_iter().collect(),
    )
}

fn load_mirror_prefs(engine: &vault_core::VaultEngine) -> EdgeMirrorPrefs {
    engine
        .db()
        .get_setting(EDGE_MIRROR_PREFS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_mirror_prefs(engine: &vault_core::VaultEngine, prefs: &EdgeMirrorPrefs) {
    if let Ok(json) = serde_json::to_string(prefs) {
        let _ = engine.db().set_setting(EDGE_MIRROR_PREFS_KEY, &json);
    }
}

fn mask_token(tok: &str) -> String {
    let t = tok.trim();
    if t.is_empty() {
        return String::new();
    }
    let tail_len = t.chars().count().min(4);
    let tail: String = t
        .chars()
        .rev()
        .take(tail_len)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("****{tail}")
}

fn serialize_masked_config(
    cfg: &EdgeMirrorConfig,
    prefs: &EdgeMirrorPrefs,
    settings_extra: Option<&HashMap<String, String>>,
    effective_remote_url: &str,
    inherited_remote_token_set: bool,
    remote_session_active: bool,
) -> serde_json::Value {
    let has_token = !cfg.remote_token.trim().is_empty();
    let effective_cf_id = prefs
        .cf_access_client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            settings_extra
                .and_then(|m| m.get("cfAccessClientId"))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let effective_cf_secret = prefs
        .cf_access_client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("****"))
        .or_else(|| {
            settings_extra
                .and_then(|m| m.get("cfAccessClientSecret"))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !s.starts_with("****"))
        })
        .unwrap_or("");
    let has_cf_secret = !effective_cf_secret.is_empty();
    let cf_configured = !effective_cf_id.is_empty() && has_cf_secret;

    let mut obj = serde_json::json!({
        "nodeId": cfg.node_id,
        "nodeName": cfg.node_name,
        "mode": cfg.mode,
        "enabled": cfg.enabled,
        "remoteUrl": cfg.remote_url,
        "effectiveRemoteUrl": effective_remote_url,
        "remoteToken": "",
        "remoteTokenSet": has_token,
        "hasRemoteToken": has_token,
        "inheritedRemoteTokenSet": inherited_remote_token_set,
        "remoteSessionActive": remote_session_active,
        "remoteTokenMask": mask_token(&cfg.remote_token),
        "cfAccessClientId": effective_cf_id,
        "cfAccessClientSecret": "",
        "hasCfAccessSecret": has_cf_secret,
        "cfAccessClientSecretMask": mask_token(effective_cf_secret),
        "cfAccessConfigured": cf_configured,
        "syncIntervalMins": cfg.sync_interval_mins,
        "maxCacheBytes": cfg.max_cache_bytes,
        "autoHydrateOnDemand": cfg.auto_hydrate_on_demand,
        "syncSkills": cfg.sync_skills,
        "syncThumbnails": cfg.sync_thumbnails,
        "syncGlbPreviews": cfg.sync_glb_previews,
        "syncReferences": cfg.sync_references,
        "pinnedAssetIds": cfg.pinned_asset_ids,
        "pinnedBranches": cfg.pinned_branches,
        "pinnedCharacters": prefs.pinned_characters,
    });
    if let Some(map) = obj.as_object_mut() {
        if let Some(ref um) = prefs.upload_mode {
            map.insert("uploadMode".to_string(), serde_json::json!(um));
        }
        if let Some(ref sm) = prefs.sync_mode {
            map.insert("syncMode".to_string(), serde_json::json!(sm));
        }
        if !prefs.skill_sync_targets.is_empty() {
            map.insert(
                "skillSyncTargets".to_string(),
                serde_json::json!(prefs.skill_sync_targets),
            );
        }
        if !prefs.pinned_targets.is_empty() {
            map.insert(
                "pinnedTargets".to_string(),
                serde_json::json!(prefs.pinned_targets),
            );
        }
    }
    obj
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogDeltaQuery {
    pub since: Option<String>,
    #[serde(default)]
    pub include_thumbnails: Option<bool>,
    #[serde(default)]
    pub include_glb_previews: Option<bool>,
    #[serde(default)]
    pub include_references: Option<bool>,
    #[serde(default)]
    pub include_all_references: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorConfigUpdateRequest {
    pub node_name: Option<String>,
    pub mode: Option<EdgeMirrorMode>,
    pub enabled: Option<bool>,
    pub remote_url: Option<String>,
    pub remote_token: Option<String>,
    #[serde(default)]
    pub clear_remote_token: bool,
    pub cf_access_client_id: Option<String>,
    pub cf_access_client_secret: Option<String>,
    #[serde(default)]
    pub clear_cf_access_secret: bool,
    pub sync_interval_mins: Option<u32>,
    pub max_cache_bytes: Option<u64>,
    pub auto_hydrate_on_demand: Option<bool>,
    pub sync_skills: Option<bool>,
    pub sync_thumbnails: Option<bool>,
    pub sync_glb_previews: Option<bool>,
    #[serde(default)]
    pub sync_references: Option<bool>,
    pub pinned_asset_ids: Option<Vec<String>>,
    pub pinned_branches: Option<Vec<String>>,
    pub pinned_characters: Option<Vec<String>>,
    pub upload_mode: Option<String>,
    pub sync_mode: Option<String>,
    pub skill_sync_targets: Option<Vec<serde_json::Value>>,
    pub pinned_targets: Option<Vec<serde_json::Value>>,
}

pub type TriggerMirrorSyncRequest = MirrorSyncRequest;
pub type EvictCacheRequest = MirrorEvictRequest;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorSyncRequest {
    pub direction: Option<String>,
    pub include_skills: Option<bool>,
    pub hydrate_pinned: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorEvictRequest {
    pub target_bytes: Option<u64>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorEvictResponse {
    pub dry_run: bool,
    pub evicted_blobs: u64,
    pub evicted_chunks: u64,
    pub demoted_commits: u64,
    pub freed_bytes: u64,
    pub remaining_cache_bytes: u64,
}

// -----------------------------------------------------------------------------
// Axum Router
// -----------------------------------------------------------------------------

/// Desktop-only streaming local reverse proxy eliminating browser CORS failures when
/// the desktop WebView accesses a remote NAS vault-server (including Cloudflare Access headers).
/// Mounted inside `blob_routes` (`DefaultBodyLimit::disable()`).
pub fn remote_proxy_routes() -> Router<Arc<AppState>> {
    Router::new().route("/api/v2/remote-proxy/*path", any(handle_remote_proxy))
}

struct ReqwestChunkStream {
    rx: mpsc::Receiver<Result<Bytes, std::io::Error>>,
}

impl Stream for ReqwestChunkStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

const MAX_PROXY_REQUEST_BODY_BYTES: usize = 512 * 1024 * 1024;

/// Shared reqwest client for desktop remote-proxy with redirects DISABLED so custom
/// auth headers (`X-Vault-Token`, `CF-Access-*`) can NEVER leak cross-origin on 3xx.
fn remote_proxy_client() -> Result<&'static reqwest::Client, ApiError> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    match CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(30))
            .tcp_keepalive(Some(Duration::from_secs(30)))
            .build()
            .map_err(|e| e.to_string())
    }) {
        Ok(c) => Ok(c),
        Err(msg) => Err(ApiError::internal(format!("Proxy HTTP client error: {msg}"))),
    }
}

pub(crate) fn normalize_origin_key(url: &str) -> Option<String> {
    let (scheme, host, port) = url_origin_key(url)?;
    let default_port = if scheme == "https" { 443 } else { 80 };
    let host_fmt = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    if port == default_port {
        Some(format!("{scheme}://{host_fmt}"))
    } else {
        Some(format!("{scheme}://{host_fmt}:{port}"))
    }
}

fn extract_mv_session_from_set_cookies(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let mut found: Option<String> = None;
    for val in headers.get_all(reqwest::header::SET_COOKIE) {
        let Ok(raw) = val.to_str() else {
            continue;
        };
        let mut parts = raw.split(';');
        let Some(pair) = parts.next() else {
            continue;
        };
        let Some((name, cookie_val)) = pair.split_once('=') else {
            continue;
        };
        if name.trim() != crate::auth_http::SESSION_COOKIE_NAME {
            continue;
        }
        let mut expired = false;
        for attr in parts {
            let attr_t = attr.trim();
            if let Some((ak, av)) = attr_t.split_once('=') {
                if ak.trim().eq_ignore_ascii_case("max-age") {
                    if let Ok(secs) = av.trim().parse::<i64>() {
                        if secs <= 0 {
                            expired = true;
                        }
                    }
                }
            }
        }
        let cleaned = cookie_val.trim();
        if expired || !crate::defaults::is_valid_session_cookie_value(cleaned) {
            found = None;
        } else {
            found = Some(cleaned.to_string());
        }
    }
    found
}

fn url_origin_key(url: &str) -> Option<(String, String, u16)> {
    let trimmed = url.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    let scheme_l = scheme.to_ascii_lowercase();
    if scheme_l != "http" && scheme_l != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let default_port = if scheme_l == "https" { 443 } else { 80 };
    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let (ipv6, tail) = after_bracket.split_once(']')?;
        let p = tail
            .strip_prefix(':')
            .and_then(|ps| ps.parse::<u16>().ok())
            .unwrap_or(default_port);
        (ipv6.to_ascii_lowercase(), p)
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        if let Ok(p) = ps.parse::<u16>() {
            (h.to_ascii_lowercase(), p)
        } else {
            (authority.to_ascii_lowercase(), default_port)
        }
    } else {
        (authority.to_ascii_lowercase(), default_port)
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme_l, host, port))
}

fn decode_percent_once_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Validates the RAW undecoded path suffix extracted directly from `uri.path()`.
/// Rejects single- and multi-pass encoded traversal (`%2e`, `%252e`, `%2f`, `%5c`, `%00`),
/// double-slashes, recursion into `api/v2/remote-proxy`, and any prefix outside `api/*`
/// or `mcp`/`mcp/*`.
fn validate_proxy_path_from_uri(uri_path: &str) -> Result<String, ApiError> {
    let raw = uri_path
        .strip_prefix("/api/v2/remote-proxy/")
        .ok_or_else(|| {
            ApiError::bad_request_code(
                "INVALID_PROXY_PATH",
                format!("非法的远端代理路径: '{uri_path}'"),
            )
        })?;
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.contains("//")
        || raw.contains("://")
        || raw.contains('\\')
        || raw.contains('?')
        || raw.contains('#')
        || raw.chars().any(|c| c.is_control())
    {
        return Err(ApiError::bad_request_code(
            "INVALID_PROXY_PATH",
            format!("非法的远端代理路径: '{raw}'"),
        ));
    }

    let mut cur = raw.to_string();
    for pass in 0..8 {
        let lower = cur.to_ascii_lowercase();
        if lower.contains("%2e")
            || lower.contains("%2f")
            || lower.contains("%5c")
            || lower.contains("%00")
        {
            return Err(ApiError::bad_request_code(
                "INVALID_PROXY_PATH",
                "远端代理路径禁止包含编码的路径穿越/分隔符 (%2e/%2f/%5c/%00)",
            ));
        }
        if cur.contains('\\')
            || cur.contains("//")
            || cur.contains("://")
            || cur.chars().any(|c| c.is_control())
            || cur.split('/').any(|seg| seg == "." || seg == "..")
        {
            return Err(ApiError::bad_request_code(
                "INVALID_PROXY_PATH",
                "远端代理路径禁止包含路径穿越片段 (. / ..) 或非法字符",
            ));
        }
        if lower == "api/v2/remote-proxy" || lower.starts_with("api/v2/remote-proxy/") {
            return Err(ApiError::bad_request_code(
                "INVALID_PROXY_PATH",
                "远端代理禁止递归调用自身 (/api/v2/remote-proxy)",
            ));
        }
        let next = decode_percent_once_lossy(&cur);
        if next == cur {
            break;
        }
        if pass == 7 {
            return Err(ApiError::bad_request_code(
                "INVALID_PROXY_PATH",
                "远端代理路径包含过多嵌套百分号编码",
            ));
        }
        cur = next;
    }

    if !(raw == "mcp" || raw.starts_with("mcp/") || raw.starts_with("api/")) {
        return Err(ApiError::bad_request_code(
            "INVALID_PROXY_PATH",
            format!("远端代理仅允许转发 api/* 与 mcp* 路径，拒绝: '{raw}'"),
        ));
    }
    Ok(raw.to_string())
}

fn is_skill_file_proxy_path(clean_path: &str) -> bool {
    clean_path.starts_with("api/v2/skills/")
        && (clean_path.contains("/file") || clean_path.contains("/files/"))
}

fn should_skip_proxy_req_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str().to_ascii_lowercase().as_str(),
        "host"
            | "connection"
            | "content-length"
            | "transfer-encoding"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "upgrade"
            | "accept-encoding"
            | "x-vault-token"
            | "authorization"
            | "cf-access-client-id"
            | "cf-access-client-secret"
            | "cookie"
            | "origin"
            | "referer"
    )
}

fn should_skip_proxy_resp_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str().to_ascii_lowercase().as_str(),
        "connection"
            | "transfer-encoding"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "upgrade"
            | "set-cookie"
            | "access-control-allow-origin"
            | "access-control-allow-methods"
            | "access-control-allow-headers"
            | "access-control-expose-headers"
            | "access-control-allow-credentials"
    )
}

fn extract_proxy_blob_hash(clean_path: &str) -> Option<String> {
    let rest = clean_path.strip_prefix("api/blobs/")?;
    if rest.contains('/') {
        return None;
    }
    if rest.len() != 64 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(rest.to_ascii_lowercase())
}

fn proxy_blob_query_allows_cache(query: Option<&str>) -> bool {
    let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    for pair in q.split('&') {
        let key = pair.split('=').next().unwrap_or("").trim();
        let decoded_key = decode_percent_once_lossy(key).to_ascii_lowercase();
        if decoded_key == "download" || decoded_key == "filename" {
            return false;
        }
    }
    true
}

async fn handle_remote_proxy(
    State(state): State<Arc<AppState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    if state.runtime_mode() != "desktop" {
        return Err(ApiError::forbidden(
            "远端代理接口仅在桌面端 (desktop) 本地服务中可用，服务端已禁用该路由以防止开放代理风险。",
        ));
    }

    if method == Method::OPTIONS {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    // Validate RAW undecoded URI path before forwarding verbatim
    let clean_path = validate_proxy_path_from_uri(uri.path())?;

    // Fast path: stream GET/HEAD api/blobs/{64-hex} directly from local CAS when un-ranged and non-attachment.
    // Mirrors `http_server::handle_blob_raw` to avoid full-blob RAM buffering (and reads 0 body bytes on HEAD).
    let cacheable_blob_hash = if matches!(method, Method::GET | Method::HEAD)
        && !headers.contains_key(header::RANGE)
        && proxy_blob_query_allows_cache(uri.query())
    {
        extract_proxy_blob_hash(&clean_path)
    } else {
        None
    };

    if let Some(ref hash) = cacheable_blob_hash {
        let st_hit = Arc::clone(&state);
        let h_hit = hash.clone();
        let is_head = method == Method::HEAD;
        let hit_res = run_blocking(move || {
            let _io_read = st_hit.acquire_storage_read()?;
            let cas = st_hit.cas_snapshot()?;
            if cas.locate_existing_blob(&h_hit)?.is_none() {
                return Ok::<_, ApiError>(None);
            }
            let handle = st_hit.open_blob_handle(&h_hit)?;
            let mime = if handle.raw_size > 0 {
                let end = (handle.raw_size - 1).min(31);
                handle
                    .read_range(0, end)
                    .map(|head| crate::image_meta::sniff_content_type(&head))
                    .unwrap_or("application/octet-stream")
            } else {
                "application/octet-stream"
            };
            let total_len = handle.raw_size;
            let reader = if is_head {
                None
            } else {
                Some(handle.open_stream_reader().map_err(ApiError::from)?)
            };
            if let Ok(engine) = st_hit.lock_engine() {
                let _ = engine.touch_blob_lru(&h_hit, None);
            }
            Ok(Some((reader, total_len, mime)))
        })
        .await;
        if let Ok(Some((reader_opt, total_len, ct))) = hit_res {
            let body = match reader_opt {
                Some(reader) => crate::v2_streaming::body_from_blocking_reader(reader),
                None => Body::empty(),
            };
            let etag = format!("\"{hash}\"");
            let mut resp = Response::new(body);
            *resp.status_mut() = StatusCode::OK;
            let rh = resp.headers_mut();
            rh.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
            if let Ok(lv) = HeaderValue::from_str(&total_len.to_string()) {
                rh.insert(header::CONTENT_LENGTH, lv);
            }
            if let Ok(ev) = HeaderValue::from_str(&etag) {
                rh.insert(header::ETAG, ev);
            }
            rh.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
            rh.insert(
                HeaderName::from_static("x-vault-local-cache"),
                HeaderValue::from_static("HIT"),
            );
            return Ok(resp);
        }
    }

    let incoming_token = headers
        .get("x-vault-token")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let incoming_cf_id = headers
        .get("cf-access-client-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let incoming_cf_secret = headers
        .get("cf-access-client-secret")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.starts_with("****"));

    let has_incoming_token = incoming_token.is_some();
    let st_cfg = Arc::clone(&state);
    let (base_url, auth, local_node, sync_references) = run_blocking(move || {
        let settings = st_cfg.get_settings()?;
        let (mirror_url, _, _, _) = load_mirror_remote_auth(&st_cfg);
        let (local_node, sync_references) = st_cfg
            .lock_engine()
            .ok()
            .and_then(|e| e.get_edge_mirror_config().ok())
            .map(|cfg| (Some(build_local_node_identity(&cfg)), cfg.sync_references))
            .unwrap_or((None, true));
        let raw_url = {
            let s_url = settings.remote_vault_url.trim();
            if !s_url.is_empty() {
                s_url.to_string()
            } else {
                mirror_url
            }
        };
        let validated = validate_mirror_remote_url(&raw_url)?;
        if validated.is_empty() {
            return Err(ApiError::bad_request_code(
                "REMOTE_URL_NOT_CONFIGURED",
                "未配置远端 NAS 服务地址 (remoteVaultUrl)，请先在设置或镜像配置中填写。",
            ));
        }
        let auth = RemoteAuthHeaders::from_state_with_overrides(
            &st_cfg,
            incoming_token.as_deref(),
            incoming_cf_id.as_deref(),
            incoming_cf_secret.as_deref(),
        )?
        .with_session_for_url(&st_cfg, &validated);
        Ok((validated, auth, local_node, sync_references))
    })
    .await?;

    let sent_stored_session_cookie = auth
        .session_cookie
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some();

    let target_url = match uri.query() {
        Some(q) if !q.is_empty() => {
            if q.chars().any(|c| c.is_control()) {
                return Err(ApiError::bad_request_code(
                    "INVALID_PROXY_PATH",
                    "远端代理查询参数包含非法控制字符",
                ));
            }
            format!("{base_url}/{clean_path}?{q}")
        }
        _ => format!("{base_url}/{clean_path}"),
    };

    let req_method = reqwest::Method::from_bytes(method.as_str().as_bytes())
        .map_err(|_| ApiError::bad_request(format!("Unsupported HTTP method: {method}")))?;

    let client = remote_proxy_client()?;

    let mut req_builder = client
        .request(req_method, &target_url)
        .header(reqwest::header::ACCEPT_ENCODING, "identity");
    for (name, val) in &headers {
        if should_skip_proxy_req_header(name) {
            continue;
        }
        if let Ok(req_name) = reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()) {
            if let Ok(req_val) = reqwest::header::HeaderValue::from_bytes(val.as_bytes()) {
                req_builder = req_builder.header(req_name, req_val);
            }
        }
    }
    req_builder = apply_remote_auth(req_builder, &auth);
    if let Some(ref node) = local_node {
        req_builder = apply_node_identity_headers(req_builder, node);
    }

    if !matches!(method, Method::GET | Method::HEAD) {
        let req_bytes = axum::body::to_bytes(body, MAX_PROXY_REQUEST_BODY_BYTES)
            .await
            .map_err(|e| ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: format!("读取代理请求体失败或超过上限: {e}"),
                error_code: Some("PAYLOAD_TOO_LARGE"),
                extra: None,
            })?;
        if !req_bytes.is_empty() {
            req_builder = crate::transfer_telemetry::with_counting_upload_body(
                req_builder,
                req_bytes,
                Arc::clone(&state.transfers),
                None,
            );
        }
    }

    let mut upstream_resp = req_builder.send().await.map_err(|e| {
        if e.is_timeout() {
            ApiError {
                status: StatusCode::GATEWAY_TIMEOUT,
                message: format!("远端 NAS 请求超时 ({target_url}): {e}"),
                error_code: Some("UPSTREAM_TIMEOUT"),
                extra: None,
            }
        } else {
            ApiError {
                status: StatusCode::BAD_GATEWAY,
                message: format!("无法连接远端 NAS ({target_url}): {e}"),
                error_code: Some("UPSTREAM_UNAVAILABLE"),
                extra: None,
            }
        }
    })?;

    let status = upstream_resp.status();
    let status_u16 = status.as_u16();
    let final_url = upstream_resp.url().to_string();

    // Never follow redirects blindly: inspect Location for Cloudflare Access or cross-origin SSRF
    if status.is_redirection() {
        let location = upstream_resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string();
        if is_cf_access_url(&location) || is_cf_access_url(&final_url) {
            return Err(ApiError::cf_access_required(format!(
                "检测到远端请求被 Cloudflare Access 重定向拦截 (HTTP {status_u16})。请在连接/镜像设置中配置 Service Token 的 CF-Access-Client-Id 与 CF-Access-Client-Secret，或在 Cloudflare Zero Trust 控制台为 /api/* 与 /mcp 路径配置 Bypass / Service Auth 策略。"
            )));
        }
        if !location.is_empty() && !location.starts_with('/') {
            let base_origin = url_origin_key(&base_url);
            let loc_origin = url_origin_key(&location);
            if loc_origin.is_some() && loc_origin != base_origin {
                return Err(ApiError {
                    status: StatusCode::BAD_GATEWAY,
                    message: format!(
                        "远端服务返回跨源重定向 (HTTP {status_u16})，代理已拒绝转发以避免凭证泄露。"
                    ),
                    error_code: Some("UPSTREAM_CROSS_ORIGIN_REDIRECT"),
                    extra: None,
                });
            }
        }
    }

    // Capture / clear per-origin remote `mv_session` cookie BEFORE filtering Set-Cookie out
    if status.is_success() && (clean_path == "api/auth/login" || clean_path == "api/auth/setup") {
        if let Some(cookie_val) = extract_mv_session_from_set_cookies(upstream_resp.headers()) {
            state.set_remote_session_cookie(&base_url, &cookie_val);
        }
    } else if status.is_success() && clean_path == "api/auth/logout" {
        state.clear_remote_session_cookie(&base_url);
        let origin_key = normalize_remote_key(&base_url);
        state
            .mirror_runtime
            .last_proxy_checkin
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&origin_key);
    } else if status_u16 == 401
        && clean_path != "api/auth/login"
        && clean_path != "api/auth/setup"
        && sent_stored_session_cookie
        && !has_incoming_token
        && auth.api_token.is_none()
    {
        state.clear_remote_session_cookie(&base_url);
    }

    let resp_ct = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let mut resp_headers = HeaderMap::new();
    for (name, val) in upstream_resp.headers() {
        let ax_name = match HeaderName::from_bytes(name.as_str().as_bytes()) {
            Ok(n) => n,
            Err(_) => continue,
        };
        if should_skip_proxy_resp_header(&ax_name) {
            continue;
        }
        if let Ok(ax_val) = HeaderValue::from_bytes(val.as_bytes()) {
            resp_headers.append(ax_name, ax_val);
        }
    }

    let is_html = resp_ct.to_ascii_lowercase().contains("text/html");
    let final_is_cf_url = is_cf_access_url(&final_url);

    // Lightweight throttled checkin so Desktop clients browsing NAS appear online in `knownNodes`.
    // Skips public probe routes, HTML/CF-Access responses, and refreshes session cookies post-login.
    if should_trigger_proxy_checkin(
        state.runtime_mode(),
        status.is_success(),
        &clean_path,
        is_html,
        final_is_cf_url,
    ) {
        let origin_key = normalize_remote_key(&base_url);
        let should_checkin = {
            let mut map = state
                .mirror_runtime
                .last_proxy_checkin
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let due = map
                .get(&origin_key)
                .map(|t| t.elapsed() >= PROXY_CHECKIN_INTERVAL)
                .unwrap_or(true);
            if due {
                map.insert(origin_key.clone(), Instant::now());
            }
            due
        };
        if should_checkin {
            let st_ci = Arc::clone(&state);
            let url_ci = base_url.clone();
            let auth_ci = auth.clone().with_session_for_url(&state, &base_url);
            tokio::spawn(async move {
                let ok = match build_mirror_http_client() {
                    Ok(c) => {
                        send_node_checkin_nonfatal(&st_ci, &c, &url_ci, &auth_ci, "remote_browse")
                            .await
                    }
                    Err(_) => false,
                };
                if !ok {
                    st_ci
                        .mirror_runtime
                        .last_proxy_checkin
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&origin_key);
                }
            });
        }
    }
    if final_is_cf_url || (is_html && !is_skill_file_proxy_path(&clean_path)) {
        let bytes = upstream_resp
            .bytes()
            .await
            .map_err(|e| ApiError {
                status: StatusCode::BAD_GATEWAY,
                message: format!("读取远端响应失败: {e}"),
                error_code: Some("UPSTREAM_UNAVAILABLE"),
                extra: None,
            })?;
        let preview = preview_utf8(&bytes, 4096);
        if let Some(cf_msg) =
            detect_cloudflare_access_block(status_u16, &resp_ct, &final_url, &preview)
        {
            return Err(ApiError::cf_access_required(cf_msg));
        }
        let mut resp = Response::new(Body::from(bytes));
        *resp.status_mut() =
            StatusCode::from_u16(status_u16).unwrap_or(StatusCode::BAD_GATEWAY);
        *resp.headers_mut() = resp_headers;
        return Ok(resp);
    }

    let write_through_hash: Option<String> = if method == Method::GET
        && status == reqwest::StatusCode::OK
        && sync_references
        && resp_ct.trim().to_ascii_lowercase().starts_with("image/")
        && upstream_resp.content_length().unwrap_or(0) <= PROXY_BLOB_CACHE_MAX_BYTES
    {
        cacheable_blob_hash.clone()
    } else {
        None
    };
    if cacheable_blob_hash.is_some() {
        resp_headers.insert(
            HeaderName::from_static("x-vault-local-cache"),
            HeaderValue::from_static("MISS"),
        );
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let transfers_dl = Arc::clone(&state.transfers);
    let st_wt = Arc::clone(&state);
    let initial_cap = upstream_resp
        .content_length()
        .unwrap_or(0)
        .min(256 * 1024) as usize;
    tokio::spawn(async move {
        let mut cache_buf: Option<Vec<u8>> = write_through_hash
            .as_ref()
            .map(|_| Vec::with_capacity(initial_cap));
        let mut clean_eof = false;
        loop {
            match upstream_resp.chunk().await {
                Ok(Some(chunk)) => {
                    transfers_dl.record_download_bytes(chunk.len() as u64);
                    if let Some(ref mut buf) = cache_buf {
                        if (buf.len() as u64).saturating_add(chunk.len() as u64)
                            <= PROXY_BLOB_CACHE_MAX_BYTES
                        {
                            buf.extend_from_slice(&chunk);
                        } else {
                            cache_buf = None;
                        }
                    }
                    if tx.send(Ok(chunk)).await.is_err() {
                        cache_buf = None;
                        break;
                    }
                }
                Ok(None) => {
                    clean_eof = true;
                    break;
                }
                Err(err) => {
                    cache_buf = None;
                    let _ = tx.send(Err(std::io::Error::other(err.to_string()))).await;
                    break;
                }
            }
        }
        if clean_eof {
            if let (Some(h), Some(buf)) = (write_through_hash, cache_buf) {
                if !buf.is_empty() && (buf.len() as u64) <= PROXY_BLOB_CACHE_MAX_BYTES {
                    let _ = run_blocking(move || {
                        let _ = st_wt.put_verified_blob(&h, &buf)?;
                        if let Ok(engine) = st_wt.lock_engine() {
                            // Pass `None` so existing `pinned = 1` LRU entries are never unpinned.
                            let _ = engine.touch_blob_lru(&h, None);
                        }
                        Ok(())
                    })
                    .await;
                }
            }
        }
        drop(tx);
    });

    let mut resp = Response::new(Body::from_stream(ReqwestChunkStream { rx }));
    *resp.status_mut() = StatusCode::from_u16(status_u16).unwrap_or(StatusCode::BAD_GATEWAY);
    *resp.headers_mut() = resp_headers;
    Ok(resp)
}

pub fn mirror_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v2/sync/placeholder",
            post(handle_create_placeholder),
        )
        .route(
            "/api/v2/sync/placeholder/:commit_id/progress",
            post(handle_placeholder_progress),
        )
        .route(
            "/api/v2/sync/placeholder/:commit_id",
            delete(handle_cancel_placeholder),
        )
        .route(
            "/api/v2/sync/placeholders",
            get(handle_list_placeholders),
        )
        .route(
            "/api/v2/sync/catalog-delta",
            get(handle_catalog_delta),
        )
        .route(
            "/api/v2/mirror/config",
            get(handle_get_mirror_config).put(handle_put_mirror_config),
        )
        .route("/api/v2/mirror/status", get(handle_get_mirror_status))
        .route("/api/v2/mirror/sync", post(handle_trigger_mirror_sync))
        .route(
            "/api/v2/mirror/nodes/checkin",
            post(handle_mirror_node_checkin),
        )
        .route(
            "/api/v2/mirror/nodes/:node_id",
            delete(handle_delete_mirror_node),
        )
        .route(
            "/api/v2/mirror/hydrate/:commit_id",
            post(handle_hydrate_commit),
        )
        .route("/api/v2/mirror/evict", post(handle_evict_cache))
        .route("/api/v2/mirror/pin-cache", post(handle_pin_cache))
        .route(
            "/api/v2/mirror/detect-local-env",
            post(handle_detect_local_env),
        )
}

async fn handle_mirror_node_checkin(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MirrorNodeCheckinRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let node_id = sanitize_node_field(&req.node_id, 128).ok_or_else(|| {
        ApiError::bad_request("nodeId must be non-empty, <= 128 chars, and free of control chars")
    })?;
    let node_name = sanitize_node_field(&req.node_name, 128).ok_or_else(|| {
        ApiError::bad_request("nodeName must be non-empty, <= 128 chars, and free of control chars")
    })?;
    let now_str = Utc::now().to_rfc3339();
    let rec = KnownMirrorNodeRecord {
        node_id: node_id.clone(),
        node_name,
        mode: req.mode,
        platform: req.platform.unwrap_or_default(),
        arch: req.arch.unwrap_or_default(),
        version: req.version.unwrap_or_default(),
        last_seen_at: now_str.clone(),
        last_sync_at: req.last_sync_at,
        last_action: req.last_action.or_else(|| Some("checkin".to_string())),
        cache_bytes: req.cache_bytes,
        pending_placeholders: req.pending_placeholders,
    };

    let st = Arc::clone(&state);
    let node_id_out = node_id.clone();
    run_blocking(move || {
        let engine = st.lock_engine()?;
        let _ = upsert_known_mirror_node(&engine, rec);
        Ok(())
    })
    .await?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "nodeId": node_id_out,
        "lastSeenAt": now_str,
    })))
}

async fn handle_delete_mirror_node(
    State(state): State<Arc<AppState>>,
    Path(raw_node_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let node_id = sanitize_node_field(&raw_node_id, 128).ok_or_else(|| {
        ApiError::bad_request("nodeId must be non-empty, <= 128 chars, and free of control chars")
    })?;
    let node_id_chk = node_id.clone();
    let removed = run_blocking(move || {
        let engine = state.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        if cfg.node_id.trim() == node_id_chk {
            return Err(ApiError::bad_request("不能移除当前本机节点"));
        }
        let mut prefs = load_mirror_prefs(&engine);
        let before = prefs.known_nodes.len();
        prefs.known_nodes.retain(|n| n.node_id != node_id_chk);
        let removed = prefs.known_nodes.len() < before;
        if removed {
            save_mirror_prefs(&engine, &prefs);
        }
        Ok(removed)
    })
    .await?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "nodeId": node_id,
        "removed": removed,
    })))
}

async fn run_blocking<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(format!("Mirror worker join error: {e}")))?
}

// -----------------------------------------------------------------------------
// Placeholder & Catalog Delta Handlers
// -----------------------------------------------------------------------------

async fn handle_create_placeholder(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreatePlaceholderCommitInput>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let origin_node_id = req.origin_node_id.clone();
    let origin_node_name = req.origin_node_name.clone();
    let res = run_blocking(move || {
        let engine = state.lock_engine()?;
        let out = engine.create_placeholder_commit(req)?;
        if !origin_node_id.trim().is_empty() {
            let name = if origin_node_name.trim().is_empty() {
                origin_node_id.clone()
            } else {
                origin_node_name
            };
            let _ = upsert_known_mirror_node(
                &engine,
                KnownMirrorNodeRecord {
                    node_id: origin_node_id,
                    node_name: name,
                    last_seen_at: Utc::now().to_rfc3339(),
                    last_action: Some("create_placeholder".to_string()),
                    ..Default::default()
                },
            );
        }
        Ok(serde_json::to_value(out).map_err(|e| ApiError::internal(e.to_string()))?)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_placeholder_progress(
    State(state): State<Arc<AppState>>,
    Path(commit_id): Path<String>,
    Json(req): Json<PlaceholderProgressUpdate>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let res = run_blocking(move || {
        let engine = state.lock_engine()?;
        let out = engine.update_placeholder_progress(&commit_id, req)?;
        Ok(serde_json::to_value(out).map_err(|e| ApiError::internal(e.to_string()))?)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_cancel_placeholder(
    State(state): State<Arc<AppState>>,
    Path(commit_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let res = run_blocking(move || {
        let engine = state.lock_engine()?;
        let out = engine.cancel_placeholder_commit(&commit_id)?;
        Ok(serde_json::to_value(out).map_err(|e| ApiError::internal(e.to_string()))?)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_list_placeholders(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let res = run_blocking(move || {
        let engine = state.lock_engine()?;
        let items = engine.list_placeholder_commits()?;
        Ok(serde_json::json!({ "placeholders": items }))
    })
    .await?;
    Ok(Json(res))
}

async fn handle_catalog_delta(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<CatalogDeltaQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let caller_node = extract_node_identity_from_headers(&headers, "catalog_delta");
    let res = run_blocking(move || {
        let engine = state.lock_engine()?;
        if let Some(node) = caller_node {
            let _ = upsert_known_mirror_node(&engine, node);
        }
        let cfg = engine.get_edge_mirror_config()?;
        let include_references = query.include_references.unwrap_or(true);
        let include_all_references =
            query.include_all_references.unwrap_or(false) && include_references;
        let mut delta = engine.get_catalog_delta_since_with_options(
            query.since.as_deref(),
            &cfg.node_id,
            &cfg.node_name,
            include_all_references,
        )?;
        if query.include_glb_previews == Some(false) {
            delta.preview_glbs.clear();
        }
        if !include_references {
            delta.reference_metas.clear();
        }
        let placeholders = engine.list_placeholder_commits().unwrap_or_default();
        let mut val = serde_json::to_value(&delta).map_err(|e| ApiError::internal(e.to_string()))?;
        if let Some(map) = val.as_object_mut() {
            map.insert(
                "placeholders".to_string(),
                serde_json::to_value(&placeholders).unwrap_or(serde_json::json!([])),
            );
            if query.include_thumbnails == Some(false) {
                map.insert("thumbnailsIncluded".to_string(), serde_json::json!(false));
            } else {
                map.insert("thumbnailsIncluded".to_string(), serde_json::json!(true));
            }
        }
        Ok(val)
    })
    .await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// Mirror Config / Status / Sync / Hydrate / Evict Handlers
// -----------------------------------------------------------------------------

pub async fn get_mirror_config_json(
    state: &Arc<AppState>,
) -> Result<serde_json::Value, ApiError> {
    let st = Arc::clone(state);
    run_blocking(move || {
        let settings = st.get_settings().ok();
        let engine = st.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let prefs = load_mirror_prefs(&engine);
        let effective_url = resolve_effective_mirror_remote_url(&cfg, settings.as_ref());
        let inherited_token_set = settings
            .as_ref()
            .map(|s| !s.remote_api_token.trim().is_empty())
            .unwrap_or(false);
        let session_active = !effective_url.is_empty()
            && st.get_remote_session_cookie(&effective_url).is_some();
        Ok(serialize_masked_config(
            &cfg,
            &prefs,
            settings.as_ref().map(|s| &s.extra),
            &effective_url,
            inherited_token_set,
            session_active,
        ))
    })
    .await
}

async fn handle_get_mirror_config(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(get_mirror_config_json(&state).await?))
}

pub async fn save_mirror_config_json(
    state: &Arc<AppState>,
    req: MirrorConfigUpdateRequest,
) -> Result<serde_json::Value, ApiError> {
    let st = Arc::clone(state);
    run_blocking(move || {
        let is_desktop = st.runtime_mode() == "desktop";
        let mut settings = st.get_settings().ok();
        let mut sync_url: Option<String> = None;
        let mut sync_token: Option<Option<String>> = None;
        let mut sync_cf_id: Option<String> = None;
        let mut sync_cf_secret: Option<Option<String>> = None;

        let (saved, prefs) = {
            let engine = st.lock_engine()?;
            let mut cfg = engine.get_edge_mirror_config()?;
            let mut prefs = load_mirror_prefs(&engine);
            let prev_remote_key = normalize_remote_key(&cfg.remote_url);
            let prev_sync_references = cfg.sync_references;

            if let Some(nn) = req.node_name {
                cfg.node_name = nn.trim().to_string();
            }
            if let Some(mode) = req.mode {
                cfg.mode = mode;
            }
            if let Some(enabled) = req.enabled {
                cfg.enabled = enabled;
            }
            if let Some(url) = req.remote_url {
                let validated = validate_mirror_remote_url(&url)?;
                cfg.remote_url = validated.clone();
                if is_desktop && !validated.is_empty() {
                    sync_url = Some(validated);
                }
            }
            if req.clear_remote_token {
                cfg.remote_token.clear();
                if is_desktop {
                    sync_token = Some(None);
                }
            } else if let Some(tok) = req.remote_token {
                let trimmed = tok.trim();
                // Never overwrite an existing token with blank or masked placeholder text
                if !trimmed.is_empty() && !trimmed.starts_with("****") {
                    cfg.remote_token = trimmed.to_string();
                    if is_desktop {
                        sync_token = Some(Some(trimmed.to_string()));
                    }
                }
            }
            if let Some(cf_id) = req.cf_access_client_id {
                let trimmed = cf_id.trim();
                prefs.cf_access_client_id = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
                if is_desktop {
                    sync_cf_id = Some(trimmed.to_string());
                }
            }
            if req.clear_cf_access_secret {
                prefs.cf_access_client_secret = None;
                if is_desktop {
                    sync_cf_secret = Some(None);
                }
            } else if let Some(cf_sec) = req.cf_access_client_secret {
                let trimmed = cf_sec.trim();
                if !trimmed.is_empty() && !trimmed.starts_with("****") {
                    prefs.cf_access_client_secret = Some(trimmed.to_string());
                    if is_desktop {
                        sync_cf_secret = Some(Some(trimmed.to_string()));
                    }
                }
            }
            if let Some(mins) = req.sync_interval_mins {
                cfg.sync_interval_mins = mins;
            }
            if let Some(max_b) = req.max_cache_bytes {
                cfg.max_cache_bytes = max_b;
            }
            if let Some(ah) = req.auto_hydrate_on_demand {
                cfg.auto_hydrate_on_demand = ah;
            }
            if let Some(ss) = req.sync_skills {
                cfg.sync_skills = ss;
            }
            if let Some(st_flag) = req.sync_thumbnails {
                cfg.sync_thumbnails = st_flag;
            }
            if let Some(sg) = req.sync_glb_previews {
                cfg.sync_glb_previews = sg;
            }
            if let Some(sr) = req.sync_references {
                cfg.sync_references = sr;
            }
            let new_remote_key = normalize_remote_key(&cfg.remote_url);
            if new_remote_key != prev_remote_key {
                if !new_remote_key.is_empty() {
                    prefs
                        .references_backfilled_remotes
                        .retain(|k| k != &new_remote_key);
                }
            } else if !prev_sync_references && cfg.sync_references && !new_remote_key.is_empty() {
                prefs
                    .references_backfilled_remotes
                    .retain(|k| k != &new_remote_key);
            }
            if let Some(pa) = req.pinned_asset_ids {
                cfg.pinned_asset_ids = pa;
            }
            if let Some(pb) = req.pinned_branches {
                cfg.pinned_branches = pb;
            }
            if let Some(pc) = req.pinned_characters {
                prefs.pinned_characters = pc;
            }
            if let Some(um) = req.upload_mode {
                prefs.upload_mode = Some(um.trim().to_string());
            }
            if let Some(sm) = req.sync_mode {
                prefs.sync_mode = Some(sm.trim().to_string());
            }
            if let Some(sst) = req.skill_sync_targets {
                prefs.skill_sync_targets = sst;
            }
            if let Some(pt) = req.pinned_targets {
                prefs.pinned_targets = pt;
            }

            check_docker_self_sync_guard(&st, &cfg.remote_url, cfg.enabled)?;
            let saved = engine.save_edge_mirror_config(&cfg)?;
            save_mirror_prefs(&engine, &prefs);
            (saved, prefs)
        };

        // Sync remote connection fields back into desktop AppSettings WITHOUT wiping omitted token
        if is_desktop
            && (sync_url.is_some()
                || sync_token.is_some()
                || sync_cf_id.is_some()
                || sync_cf_secret.is_some())
        {
            if let Ok(mut s) = st.get_settings() {
                if let Some(u) = sync_url {
                    s.remote_vault_url = u;
                }
                if let Some(tok_opt) = sync_token {
                    s.remote_api_token = tok_opt.unwrap_or_default();
                }
                if let Some(cid) = sync_cf_id {
                    if cid.is_empty() {
                        s.extra.remove("cfAccessClientId");
                    } else {
                        s.extra.insert("cfAccessClientId".to_string(), cid);
                    }
                }
                if let Some(sec_opt) = sync_cf_secret {
                    match sec_opt {
                        Some(sec) => {
                            s.extra.insert("cfAccessClientSecret".to_string(), sec);
                        }
                        None => {
                            s.extra.remove("cfAccessClientSecret");
                        }
                    }
                }
                if let Ok(updated) = st.update_settings(s) {
                    settings = Some(updated);
                }
            }
        }

        let effective_url = resolve_effective_mirror_remote_url(&saved, settings.as_ref());
        let inherited_token_set = settings
            .as_ref()
            .map(|s| !s.remote_api_token.trim().is_empty())
            .unwrap_or(false);
        let session_active = !effective_url.is_empty()
            && st.get_remote_session_cookie(&effective_url).is_some();
        Ok(serialize_masked_config(
            &saved,
            &prefs,
            settings.as_ref().map(|s| &s.extra),
            &effective_url,
            inherited_token_set,
            session_active,
        ))
    })
    .await
}

async fn handle_put_mirror_config(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MirrorConfigUpdateRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(save_mirror_config_json(&state, req).await?))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeLocalEnvInfo {
    pub vault_root: String,
    pub vault_root_exists: bool,
    pub workspace_root: String,
    pub workspace_root_exists: bool,
    pub blender_path: String,
    pub blender_exists: bool,
    pub pmx_editor_path: String,
    pub pmx_editor_exists: bool,
    pub md_path: String,
    pub md_exists: bool,
    pub python_path: String,
    pub python_exists: bool,
    pub auto_safety_backup: bool,
    pub auto_generate_thumbnails: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedSoftwarePaths {
    pub blender_path: Option<String>,
    pub pmx_editor_path: Option<String>,
    pub md_path: Option<String>,
    pub python_path: Option<String>,
}

fn path_exists_nonempty(raw: &str) -> bool {
    let t = raw.trim();
    !t.is_empty() && FsPath::new(t).exists()
}

fn build_local_env_info(settings: &vault_core::AppSettings) -> EdgeLocalEnvInfo {
    EdgeLocalEnvInfo {
        vault_root: settings.vault_root.clone(),
        vault_root_exists: path_exists_nonempty(&settings.vault_root),
        workspace_root: settings.workspace_root.clone(),
        workspace_root_exists: path_exists_nonempty(&settings.workspace_root),
        blender_path: settings.blender_path.clone(),
        blender_exists: path_exists_nonempty(&settings.blender_path),
        pmx_editor_path: settings.pmx_editor_path.clone(),
        pmx_editor_exists: path_exists_nonempty(&settings.pmx_editor_path),
        md_path: settings.md_path.clone(),
        md_exists: path_exists_nonempty(&settings.md_path),
        python_path: settings.python_path.clone(),
        python_exists: path_exists_nonempty(&settings.python_path),
        auto_safety_backup: settings.auto_safety_backup,
        auto_generate_thumbnails: settings.auto_generate_thumbnails,
    }
}

fn find_in_path(names: &[&str]) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

fn find_file_in_child_dirs(base: &FsPath, exe_names: &[&str], dir_prefix: &str) -> Option<String> {
    let entries = std::fs::read_dir(base).ok()?;
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let ft = e.file_type().ok()?;
            if !ft.is_dir() {
                return None;
            }
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with(dir_prefix) {
                Some(e.path())
            } else {
                None
            }
        })
        .collect();
    // Prefer higher version strings (e.g. Blender 5.3 over 4.2)
    dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    for d in dirs {
        for exe in exe_names {
            let cand = d.join(exe);
            if cand.is_file() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

/// Fast bounded software auto-detection (checks existing settings, `PATH`, and common
/// Windows install roots without walking whole drives).
pub fn detect_local_software_paths_with_state(state: &AppState) -> DetectedSoftwarePaths {
    let settings = state.get_settings().ok();

    let existing_ok = |opt: Option<&str>| -> Option<String> {
        let s = opt?.trim();
        if !s.is_empty() && FsPath::new(s).is_file() {
            Some(s.to_string())
        } else {
            None
        }
    };

    let blender_path = existing_ok(settings.as_ref().map(|s| s.blender_path.as_str()))
        .or_else(|| {
            if cfg!(windows) {
                let mut found = None;
                for root in [
                    r"C:\Program Files\Blender Foundation",
                    r"D:\Program Files\Blender Foundation",
                    r"E:\Program Files\Blender Foundation",
                ] {
                    found = find_file_in_child_dirs(FsPath::new(root), &["blender.exe"], "blender");
                    if found.is_some() {
                        break;
                    }
                }
                found
            } else {
                ["/usr/bin/blender", "/usr/local/bin/blender"]
                    .into_iter()
                    .find(|p| FsPath::new(p).is_file())
                    .map(ToOwned::to_owned)
            }
        })
        .or_else(|| {
            if cfg!(windows) {
                find_in_path(&["blender.exe"])
            } else {
                find_in_path(&["blender"])
            }
        });

    let pmx_editor_path = existing_ok(settings.as_ref().map(|s| s.pmx_editor_path.as_str()))
        .or_else(|| {
            if cfg!(windows) {
                [
                    r"C:\Program Files\PmxEditor\PmxEditor_x64.exe",
                    r"D:\Program Files\PmxEditor\PmxEditor_x64.exe",
                    r"E:\Program Files\PmxEditor\PmxEditor_x64.exe",
                    r"E:\PmxEditor\PmxEditor_x64.exe",
                    r"C:\PmxEditor\PmxEditor_x64.exe",
                ]
                .into_iter()
                .find(|p| FsPath::new(p).is_file())
                .map(ToOwned::to_owned)
            } else {
                None
            }
        });

    let md_path = existing_ok(settings.as_ref().map(|s| s.md_path.as_str()))
        .or_else(|| {
            if cfg!(windows) {
                let mut found = None;
                for root in [
                    r"C:\Program Files",
                    r"D:\Program Files",
                    r"E:\Program Files",
                ] {
                    found = find_file_in_child_dirs(
                        FsPath::new(root),
                        &[
                            "MarvelousDesigner_Personal.exe",
                            "MarvelousDesigner_Enterprise.exe",
                            "MarvelousDesigner.exe",
                        ],
                        "marvelous designer",
                    );
                    if found.is_some() {
                        break;
                    }
                }
                found
            } else {
                None
            }
        });

    let python_path = existing_ok(settings.as_ref().map(|s| s.python_path.as_str()))
        .or_else(|| {
            if cfg!(windows) {
                if let Ok(local) = std::env::var("LOCALAPPDATA") {
                    let base = PathBuf::from(local).join("Programs").join("Python");
                    if let Some(p) = find_file_in_child_dirs(&base, &["python.exe"], "python") {
                        return Some(p);
                    }
                }
                if let Ok(profile) = std::env::var("USERPROFILE") {
                    for sub in ["miniconda3", "anaconda3"] {
                        let cand = PathBuf::from(&profile).join(sub).join("python.exe");
                        if cand.is_file() {
                            return Some(cand.to_string_lossy().to_string());
                        }
                    }
                }
                find_in_path(&["python.exe", "python3.exe"])
            } else {
                ["/usr/bin/python3", "/usr/local/bin/python3"]
                    .into_iter()
                    .find(|p| FsPath::new(p).is_file())
                    .map(ToOwned::to_owned)
                    .or_else(|| find_in_path(&["python3", "python"]))
            }
        });

    DetectedSoftwarePaths {
        blender_path,
        pmx_editor_path,
        md_path,
        python_path,
    }
}

async fn handle_detect_local_env(
    State(state): State<Arc<AppState>>,
) -> Result<Json<DetectedSoftwarePaths>, ApiError> {
    if state.runtime_mode() == "docker" {
        return Err(ApiError::forbidden(
            "服务端 (Docker) 模式不支持探测本地桌面软件路径",
        ));
    }
    let res = run_blocking(move || Ok(detect_local_software_paths_with_state(&state))).await?;
    Ok(Json(res))
}

pub async fn get_mirror_status_json(
    state: &Arc<AppState>,
) -> Result<serde_json::Value, ApiError> {
    let running = state.mirror_runtime.is_running();
    let st = Arc::clone(state);
    let runtime_mode = state.runtime_mode().to_string();
    run_blocking(move || {
        let settings = st.get_settings()?;
        let engine = st.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let mut ms = engine.get_edge_mirror_state()?;
        let placeholders = engine.list_placeholder_commits().unwrap_or_default();
        let all_versions = engine.db().list_all_versions_raw().unwrap_or_default();
        let remote_stubs = all_versions
            .iter()
            .filter(|v| v.sync_state == CommitSyncState::RemoteStub)
            .count() as u64;
        let stats = vault_core::compute_storage_stats_db_part(engine.db()).ok();
        let cached_blobs = stats.as_ref().map(|s| s.unique_files).unwrap_or(0);
        let cache_bytes = stats
            .as_ref()
            .map(|s| s.compressed_payload_bytes)
            .unwrap_or(0);
        let prefs = load_mirror_prefs(&engine);
        let skill_target_dirs: Vec<String> =
            resolve_skill_target_dirs(&settings.workspace_root, &prefs.skill_sync_targets)
                .into_iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
        let pinned_count = (cfg.pinned_asset_ids.len()
            + cfg.pinned_branches.len()
            + prefs.pinned_characters.len()) as u64;
        let total_skills = engine
            .list_skills(None, None, false)
            .map(|s| s.len() as u64)
            .unwrap_or(0);
        ms.skill_sync_summary.total_skills = total_skills;

        let next_sync_at = if cfg.enabled && cfg.sync_interval_mins > 0 {
            ms.last_sync_at
                .as_deref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| {
                    (dt.with_timezone(&Utc)
                        + chrono::Duration::minutes(cfg.sync_interval_mins as i64))
                    .to_rfc3339()
                })
        } else {
            None
        };

        let local_env = build_local_env_info(&settings);
        let pending_placeholders = placeholders.len() as u64;
        let known_nodes =
            build_known_nodes_list(&cfg, &ms, &prefs, cache_bytes, pending_placeholders);

        Ok(serde_json::json!({
            "nodeId": cfg.node_id,
            "nodeName": cfg.node_name,
            "mode": cfg.mode,
            "enabled": cfg.enabled,
            "running": running,
            "remoteUrl": cfg.remote_url,
            "vaultRoot": settings.vault_root,
            "workspaceRoot": settings.workspace_root,
            "runtimeMode": runtime_mode,
            "skillTargetDirs": skill_target_dirs,
            "localEnv": local_env,
            "syncIntervalMins": cfg.sync_interval_mins,
            "lastSyncAt": ms.last_sync_at,
            "lastSyncOk": ms.last_sync_ok,
            "lastSyncError": ms.last_sync_error,
            "nextSyncAt": next_sync_at,
            "pendingPlaceholders": pending_placeholders,
            "remoteStubs": remote_stubs,
            "cachedBlobs": cached_blobs,
            "cacheBytes": cache_bytes,
            "maxCacheBytes": cfg.max_cache_bytes,
            "pinnedCount": pinned_count,
            "skillSyncSummary": ms.skill_sync_summary,
            "recentLog": ms.recent_log,
            "knownNodes": known_nodes,
        }))
    })
    .await
}

async fn handle_get_mirror_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(get_mirror_status_json(&state).await?))
}

fn push_log(ms: &mut EdgeMirrorState, level: &str, message: impl Into<String>) {
    ms.recent_log.push(MirrorLogEntry {
        timestamp: Utc::now().to_rfc3339(),
        level: level.to_string(),
        message: message.into(),
    });
    if ms.recent_log.len() > MAX_LOG_ENTRIES {
        let drop_cnt = ms.recent_log.len() - MAX_LOG_ENTRIES;
        ms.recent_log.drain(0..drop_cnt);
    }
}

fn build_mirror_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .redirect(crate::sync_client::same_origin_redirect_policy())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| ApiError::internal(format!("Mirror HTTP client error: {e}")))
}

fn apply_mirror_auth(
    req: reqwest::RequestBuilder,
    auth: &RemoteAuthHeaders,
) -> reqwest::RequestBuilder {
    apply_remote_auth(req, auth)
}

pub async fn trigger_mirror_sync_json(
    state: &Arc<AppState>,
    direction: Option<String>,
    include_skills: Option<bool>,
    hydrate_pinned: Option<bool>,
) -> Result<serde_json::Value, ApiError> {
    let Ok(_guard) = state.mirror_runtime.sync_lock.try_lock() else {
        let status = get_mirror_status_json(state).await?;
        return Ok(serde_json::json!({
            "ok": false,
            "running": true,
            "message": "镜像同步任务正在运行中，请稍候重试。",
            "status": status,
        }));
    };

    state.mirror_runtime.running.store(true, Ordering::Relaxed);
    let sync_tid = format!("mirror-sync-{}", Uuid::new_v4());
    let dir_label = direction.clone().unwrap_or_else(|| "both".to_string());
    state.transfers.start_task(
        &sync_tid,
        "mirror_sync",
        format!("多地镜像同步 ({dir_label})"),
        "sync",
        None,
        None,
        None,
        false,
    );
    state.transfers.update_task(
        &sync_tid,
        Some("syncing"),
        Some("正在执行元数据与技能同步..."),
        Some(-1.0),
        None,
        None,
        None,
        None,
    );
    let run_res = execute_mirror_sync_inner(
        Arc::clone(state),
        dir_label,
        include_skills,
        hydrate_pinned.unwrap_or(true),
        Some(sync_tid.as_str()),
    )
    .await;
    match &run_res {
        Ok(val) => {
            let msg = val
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("镜像同步完成");
            state.transfers.finish_task(&sync_tid, "succeeded", msg);
        }
        Err(err) => {
            state
                .transfers
                .finish_task(&sync_tid, "failed", &err.message);
        }
    }
    state.mirror_runtime.running.store(false, Ordering::Relaxed);

    let status = get_mirror_status_json(state).await?;
    match run_res {
        Ok(mut val) => {
            if let Some(map) = val.as_object_mut() {
                map.insert("status".to_string(), status);
            }
            Ok(val)
        }
        Err(err) => {
            let st_err = Arc::clone(state);
            let msg = err.message.clone();
            let _ = run_blocking(move || {
                let engine = st_err.lock_engine()?;
                let mut ms = engine.get_edge_mirror_state()?;
                ms.last_sync_at = Some(Utc::now().to_rfc3339());
                ms.last_sync_ok = Some(false);
                ms.last_sync_error = Some(msg.clone());
                push_log(&mut ms, "error", msg);
                engine.save_edge_mirror_state(&ms)?;
                Ok(())
            })
            .await;
            Err(err)
        }
    }
}

async fn execute_mirror_sync_inner(
    state: Arc<AppState>,
    direction_raw: String,
    include_skills_opt: Option<bool>,
    hydrate_pinned: bool,
    sync_tid: Option<&str>,
) -> Result<serde_json::Value, ApiError> {
    let dir = direction_raw.trim().to_ascii_lowercase();
    if !matches!(dir.as_str(), "both" | "push" | "pull" | "references") {
        return Err(ApiError::bad_request(format!(
            "Unsupported mirror sync direction '{}'; expected both|push|pull|references",
            direction_raw
        )));
    }
    let do_push = dir == "both" || dir == "push";
    let do_pull = dir == "both" || dir == "pull";
    let do_refs_only = dir == "references";

    let st_cfg = Arc::clone(&state);
    let (cfg, prev_state, prefs, settings, workspace_root) = run_blocking(move || {
        let settings = st_cfg.get_settings().ok();
        let ws = settings
            .as_ref()
            .map(|s| s.workspace_root.clone())
            .unwrap_or_default();
        let engine = st_cfg.lock_engine()?;
        Ok((
            engine.get_edge_mirror_config()?,
            engine.get_edge_mirror_state()?,
            load_mirror_prefs(&engine),
            settings,
            ws,
        ))
    })
    .await?;
    let remote_url = resolve_effective_mirror_remote_url(&cfg, settings.as_ref());
    if remote_url.is_empty() {
        return Err(ApiError::bad_request(
            "尚未配置远端主节点地址 (remoteUrl)，请先在镜像设置中填写。",
        ));
    }
    let auth = resolve_mirror_auth_headers(&state, &cfg, &prefs, settings.as_ref(), &remote_url);
    check_docker_self_sync_guard(&state, &remote_url, true)?;
    let local_node = build_local_node_identity(&cfg);
    let remote_key = normalize_remote_key(&remote_url);
    let include_skills = include_skills_opt.unwrap_or(cfg.sync_skills);
    let client = build_mirror_http_client()?;

    let mut pushed_commits: u64 = 0;
    let mut pulled_commits: u64 = 0;
    let mut hydrated_commits: u64 = 0;
    let mut hydrated_references: u64 = 0;
    let mut cached_reference_blobs: u64 = 0;
    let mut pushed_skills: u64 = 0;
    let mut pulled_skills: u64 = 0;
    let mut materialized_skills: u64 = 0;
    let mut materialized_dirs: Vec<String> = Vec::new();
    let mut logs: Vec<(String, String)> = Vec::new();
    let mut new_delta_cursor = prev_state.last_catalog_delta_at.clone();
    let mut skill_baselines: HashMap<String, SyncedSkillBaseline> = prefs
        .synced_skill_baselines
        .get(&remote_key)
        .cloned()
        .unwrap_or_default();
    let mut baselines_changed = false;
    let mut mark_ref_backfill = false;

    // Fetch fresh remote skill manifest BEFORE deciding pushes so stale Edge skills NEVER overwrite newer Primary NAS skills.
    let mut remote_skill_manifest_opt: Option<Vec<vault_core::SkillManifestEntry>> =
        if include_skills && do_push {
            fetch_remote_skill_manifest(&client, &remote_url, &auth, Some(&local_node), &mut logs)
                .await
        } else {
            None
        };

    // ---------- PUSH ----------
    if do_push {
        let st_local = Arc::clone(&state);
        let local_node_id = cfg.node_id.clone();
        let local_commits: Vec<(String, String)> = run_blocking(move || {
            let engine = st_local.lock_engine()?;
            let vers = engine.db().list_all_versions_raw()?;
            let ids = vers
                .into_iter()
                .filter(|v| {
                    v.sync_state == CommitSyncState::Complete
                        && (v.origin_node_id.is_empty() || v.origin_node_id == local_node_id)
                })
                .map(|v| (v.id, v.variant_id))
                .collect();
            Ok(ids)
        })
        .await?;

        // Ask remote catalog delta to skip commits already complete remotely and avoid resurrecting deleted variants/commits.
        let (remote_complete_ids, remote_deleted_variant_ids, remote_deleted_commit_ids): (
            HashSet<String>,
            HashSet<String>,
            HashSet<String>,
        ) = match apply_node_identity_headers(
            apply_mirror_auth(
                client.get(format!("{remote_url}/api/v2/sync/catalog-delta?includeThumbnails=false&includeGlbPreviews=false&includeReferences=false")),
                &auth,
            ),
            &local_node,
        )
        .send()
        .await
        {
            Ok(r) if r.status().is_success() => r
                .json::<serde_json::Value>()
                .await
                .ok()
                .map(|v| {
                    let mut complete = HashSet::new();
                    let mut live_variants = HashSet::new();
                    let mut live_commits = HashSet::new();
                    if let Some(arr) = v.get("versions").and_then(|a| a.as_array()) {
                        for item in arr {
                            if let Some(cid) = item.get("id").and_then(|s| s.as_str()) {
                                live_commits.insert(cid.to_string());
                                if item
                                    .get("syncState")
                                    .and_then(|s| s.as_str())
                                    .unwrap_or("complete")
                                    == "complete"
                                {
                                    complete.insert(cid.to_string());
                                }
                            }
                            if let Some(vid) = item.get("variantId").and_then(|s| s.as_str()) {
                                live_variants.insert(vid.to_string());
                            }
                        }
                    }
                    if let Some(arr) = v.get("variants").and_then(|a| a.as_array()) {
                        for item in arr {
                            if let Some(vid) = item.get("id").and_then(|s| s.as_str()) {
                                live_variants.insert(vid.to_string());
                            }
                        }
                    }
                    let deleted_variants: HashSet<String> = v
                        .get("deletedVariantIds")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| item.as_str())
                                .filter(|id| !live_variants.contains(*id))
                                .map(ToOwned::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    let deleted_commits: HashSet<String> = v
                        .get("deletedCommitIds")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| item.as_str())
                                .filter(|id| !live_commits.contains(*id))
                                .map(ToOwned::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    (complete, deleted_variants, deleted_commits)
                })
                .unwrap_or_default(),
            _ => (HashSet::new(), HashSet::new(), HashSet::new()),
        };

        for (vid, variant_id) in local_commits {
            if remote_complete_ids.contains(&vid) {
                continue;
            }
            if remote_deleted_commit_ids.contains(&vid)
                || remote_deleted_variant_ids.contains(&variant_id)
            {
                logs.push((
                    "info".to_string(),
                    format!("跳过推送提交 {vid}：所属模型 {variant_id} 或提交已在远端删除"),
                ));
                continue;
            }
            match push_version_to_nas(
                Arc::clone(&state),
                SyncPushRequest {
                    version_id: vid.clone(),
                    remote_url: Some(remote_url.clone()),
                    api_token: auth.api_token.clone(),
                },
            )
            .await
            {
                Ok(_) => pushed_commits += 1,
                Err(e) => {
                    logs.push(("warn".to_string(), format!("推送提交 {vid} 失败: {}", e.message)));
                }
            }
        }

        if include_skills {
            if let Some(ref remote_manifest) = remote_skill_manifest_opt {
                let (cnt, changed) = sync_push_skills_nonfatal(
                    &state,
                    &client,
                    &remote_url,
                    &auth,
                    &cfg.node_name,
                    Some(&local_node),
                    remote_manifest,
                    &mut skill_baselines,
                    &mut logs,
                    sync_tid,
                )
                .await;
                pushed_skills = cnt;
                if changed {
                    baselines_changed = true;
                }
            }
        }
    }

    // ---------- PULL ----------
    if do_pull || do_refs_only {
        let applied = pull_and_apply_remote_catalog_delta(
            &state,
            &client,
            &remote_url,
            &auth,
            Some(&local_node),
            prev_state.last_catalog_delta_at.as_deref(),
            cfg.sync_thumbnails,
            if do_pull { cfg.sync_glb_previews } else { false },
            if do_refs_only { true } else { cfg.sync_references },
            do_refs_only,
        )
        .await?;

        if do_pull {
            new_delta_cursor = Some(applied.generated_at);
        }
        if applied.references_backfilled_ok {
            mark_ref_backfill = true;
        }
        for w in applied.warnings {
            logs.push(("warn".to_string(), w));
        }
        let synced_ref_active_versions = applied.synced_ref_active_versions;
        let preview_glbs = applied.preview_glbs;
        if do_pull && (!applied.skill_manifest.is_empty() || remote_skill_manifest_opt.is_none()) {
            remote_skill_manifest_opt = Some(applied.skill_manifest);
        }
        pulled_commits = applied.stubs_written;
        let thumb_paths = applied.thumb_paths;

        // Non-fatal: bulk-hydrate all local remote_stub reference sets via zero-recompress .zst bundles.
        if do_refs_only || cfg.sync_references {
            let (hr, cb) = pull_reference_blobs_nonfatal(
                &state,
                &client,
                &remote_url,
                &auth,
                Some(&local_node),
                &synced_ref_active_versions,
                sync_tid,
                &mut logs,
            )
            .await;
            hydrated_references = hr;
            cached_reference_blobs = cb;
        }

        // Non-fatal: pull GLB preview sidecars concurrently with download byte telemetry
        if do_pull && cfg.sync_glb_previews && !preview_glbs.is_empty() {
            pull_preview_glbs_nonfatal(
                &state,
                &client,
                &remote_url,
                &auth,
                Some(&local_node),
                preview_glbs,
                sync_tid,
            )
            .await;
        }
        // Non-fatal: warm thumbnail refs count (thumbnails served by vault HTTP /api/raw)
        let _ = thumb_paths;

        // Non-fatal: pull remote skills into local Skill Hub with 3-way conflict protection
        if do_pull && include_skills {
            let remote_manifest_for_pull = match remote_skill_manifest_opt.take() {
                Some(m) if !m.is_empty() => m,
                _ => fetch_remote_skill_manifest(
                    &client,
                    &remote_url,
                    &auth,
                    Some(&local_node),
                    &mut logs,
                )
                .await
                .unwrap_or_default(),
            };
            if !remote_manifest_for_pull.is_empty() {
                let (cnt, changed) = sync_pull_skills_nonfatal(
                    &state,
                    &client,
                    &remote_url,
                    &auth,
                    &cfg.node_name,
                    Some(&local_node),
                    remote_manifest_for_pull,
                    !do_push,
                    sync_tid,
                    &mut skill_baselines,
                    &mut logs,
                )
                .await;
                pulled_skills = cnt;
                if changed {
                    baselines_changed = true;
                }
            }
            if state.runtime_mode() == "desktop" {
                let target_dirs =
                    resolve_skill_target_dirs(&workspace_root, &prefs.skill_sync_targets);
                if !target_dirs.is_empty() {
                    let st_mat = Arc::clone(&state);
                    if let Ok((mat_cnt, mat_dirs, mat_logs)) = run_blocking(move || {
                        let engine = st_mat.lock_engine()?;
                        Ok(materialize_skills_to_dirs(&engine, &target_dirs))
                    })
                    .await
                    {
                        materialized_skills = mat_cnt;
                        materialized_dirs = mat_dirs;
                        logs.extend(mat_logs);
                    }
                }
            }
        }

        // Hydrate pinned commits if requested (never attempts to hydrate incomplete remote placeholders)
        if do_pull && hydrate_pinned {
            let st_pin = Arc::clone(&state);
            let cfg_pin = cfg.clone();
            let prefs_pin = prefs.clone();
            let stubs_to_hydrate = run_blocking(move || {
                let engine = st_pin.lock_engine()?;
                let (pinned_assets, pinned_branches) =
                    resolve_effective_pinned_targets(&engine, &cfg_pin, &prefs_pin);
                let versions = engine.db().list_all_versions_raw()?;
                let mut ids = Vec::new();
                for v in versions {
                    if v.sync_state != CommitSyncState::RemoteStub {
                        continue;
                    }
                    let (aid, _) = engine
                        .db()
                        .resolve_asset_ids(&v.variant_id)
                        .unwrap_or_else(|_| (v.variant_id.clone(), None));
                    let branch_key = format!("{aid}:{}", v.branch_name);
                    if pinned_assets.iter().any(|a| a == &aid || a == &v.variant_id)
                        || pinned_branches.iter().any(|b| b == &branch_key)
                    {
                        ids.push(v.id);
                    }
                }
                Ok(ids)
            })
            .await?;

            for cid in stubs_to_hydrate {
                let commit_lock = state.mirror_runtime.commit_hydrate_lock(&cid);
                let _commit_guard = commit_lock.lock().await;
                match hydrate_single_commit_from_remote_with_auth(
                    &state,
                    &remote_url,
                    &auth,
                    &cid,
                )
                .await
                {
                    Ok(_) => hydrated_commits += 1,
                    Err(e) => {
                        logs.push(("warn".to_string(), format!("置顶提交 {cid} 自动拉取失败: {}", e.message)));
                    }
                }
            }
        }
    }

    let ref_suffix = if hydrated_references > 0 || cached_reference_blobs > 0 {
        format!("，缓存参考图 {hydrated_references} 套 / {cached_reference_blobs} 张")
    } else {
        String::new()
    };
    let summary_msg = if !materialized_dirs.is_empty() {
        format!(
            "同步完成 (direction={dir}): 推送 {pushed_commits} 提交 / {pushed_skills} 技能，拉取 {pulled_commits} 提交 / {pulled_skills} 技能，自动 Hydrate {hydrated_commits} 项{ref_suffix}，落盘 {materialized_skills} 技能到 {} 个本地目录",
            materialized_dirs.len()
        )
    } else {
        format!(
            "同步完成 (direction={dir}): 推送 {pushed_commits} 提交 / {pushed_skills} 技能，拉取 {pulled_commits} 提交 / {pulled_skills} 技能，自动 Hydrate {hydrated_commits} 项{ref_suffix}"
        )
    };

    let st_save = Arc::clone(&state);
    let summary_for_log = summary_msg.clone();
    run_blocking(move || {
        let engine = st_save.lock_engine()?;
        let mut ms = engine.get_edge_mirror_state()?;
        ms.last_sync_at = Some(Utc::now().to_rfc3339());
        ms.last_sync_ok = Some(true);
        ms.last_sync_error = None;
        ms.last_catalog_delta_at = new_delta_cursor;
        ms.skill_sync_summary.last_pushed = pushed_skills;
        ms.skill_sync_summary.last_pulled = pulled_skills;
        ms.skill_sync_summary.total_skills = engine
            .list_skills(None, None, false)
            .map(|s| s.len() as u64)
            .unwrap_or(0);
        for (lvl, msg) in logs {
            push_log(&mut ms, &lvl, msg);
        }
        push_log(&mut ms, "info", summary_for_log);
        engine.save_edge_mirror_state(&ms)?;
        if baselines_changed || mark_ref_backfill {
            let mut latest_prefs = load_mirror_prefs(&engine);
            if baselines_changed {
                latest_prefs
                    .synced_skill_baselines
                    .insert(remote_key.clone(), skill_baselines);
            }
            if mark_ref_backfill
                && !remote_key.is_empty()
                && !latest_prefs
                    .references_backfilled_remotes
                    .iter()
                    .any(|k| k == &remote_key)
            {
                latest_prefs.references_backfilled_remotes.push(remote_key);
            }
            save_mirror_prefs(&engine, &latest_prefs);
        }
        Ok(())
    })
    .await?;

    // Best-effort non-fatal checkin so Primary NAS shows fresh online/cache/sync telemetry.
    send_node_checkin_nonfatal(&state, &client, &remote_url, &auth, &format!("sync:{dir}")).await;

    Ok(serde_json::json!({
        "ok": true,
        "direction": dir,
        "pushedCommits": pushed_commits,
        "pulledCommits": pulled_commits,
        "hydratedCommits": hydrated_commits,
        "hydratedReferences": hydrated_references,
        "cachedReferenceBlobs": cached_reference_blobs,
        "pushedSkills": pushed_skills,
        "pulledSkills": pulled_skills,
        "materializedSkills": materialized_skills,
        "materializedDirs": materialized_dirs,
        "message": summary_msg,
    }))
}

async fn handle_trigger_mirror_sync(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MirrorSyncRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(
        trigger_mirror_sync_json(&state, req.direction, req.include_skills, req.hydrate_pinned)
            .await?,
    ))
}

struct AppliedCatalogDelta {
    generated_at: String,
    stubs_written: u64,
    thumb_paths: Vec<String>,
    preview_glbs: Vec<vault_core::BlobPreviewGlbRecord>,
    skill_manifest: Vec<vault_core::SkillManifestEntry>,
    synced_ref_active_versions: HashMap<String, String>,
    references_backfilled_ok: bool,
    warnings: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
async fn pull_and_apply_remote_catalog_delta(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    local_node: Option<&LocalNodeIdentity>,
    since: Option<&str>,
    include_thumbnails: bool,
    include_glb_previews: bool,
    include_references: bool,
    force_all_references: bool,
) -> Result<AppliedCatalogDelta, ApiError> {
    let remote_key = normalize_remote_key(remote_url);
    let already_backfilled = if include_references && !force_all_references {
        let st_check = Arc::clone(state);
        let rk = remote_key.clone();
        run_blocking(move || {
            let engine = st_check.lock_engine()?;
            let prefs = load_mirror_prefs(&engine);
            Ok(!rk.is_empty() && prefs.references_backfilled_remotes.iter().any(|k| k == &rk))
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };
    let since_nonempty = since.map(str::trim).filter(|s| !s.is_empty());
    let mut use_all_references =
        include_references && (force_all_references || since_nonempty.is_none() || !already_backfilled);

    let mut generated_at = String::new();
    let mut total_stubs_written: u64 = 0;
    let mut all_thumb_paths: Vec<String> = Vec::new();
    let mut preview_glbs: Vec<vault_core::BlobPreviewGlbRecord> = Vec::new();
    let mut skill_manifest: Vec<vault_core::SkillManifestEntry> = Vec::new();
    let mut synced_ref_active_versions: HashMap<String, String> = HashMap::new();
    let mut references_backfilled_ok = false;
    let mut warnings: Vec<String> = Vec::new();

    for attempt in 0..2 {
        let mut qs = format!(
            "includeThumbnails={include_thumbnails}&includeGlbPreviews={include_glb_previews}&includeReferences={include_references}"
        );
        if use_all_references {
            qs.push_str("&includeAllReferences=true");
        }
        if let Some(s) = since_nonempty {
            qs.push_str(&format!("&since={}", urlencoded(s)));
        }
        let mut delta_req = apply_mirror_auth(
            client.get(format!("{remote_url}/api/v2/sync/catalog-delta?{qs}")),
            auth,
        );
        if let Some(node) = local_node {
            delta_req = apply_node_identity_headers(delta_req, node);
        }
        let delta_resp = delta_req
            .send()
            .await
            .map_err(|e| ApiError::internal(format!("拉取远端 catalog-delta 失败: {e}")))?;

        let delta_status = delta_resp.status();
        let delta_code = delta_status.as_u16();
        let delta_ct = delta_resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let delta_url = delta_resp.url().to_string();
        if !delta_status.is_success()
            || delta_ct.to_ascii_lowercase().contains("text/html")
            || is_cf_access_url(&delta_url)
        {
            let raw_bytes = delta_resp.bytes().await.unwrap_or_default();
            let preview = preview_utf8(&raw_bytes, 4096);
            if let Some(cf_msg) =
                detect_cloudflare_access_block(delta_code, &delta_ct, &delta_url, &preview)
            {
                return Err(ApiError::cf_access_required(cf_msg));
            }
            return Err(ApiError::internal(format!(
                "GET /api/v2/sync/catalog-delta failed (HTTP {delta_code}): {preview}"
            )));
        }

        let raw_val: serde_json::Value = delta_resp
            .json()
            .await
            .map_err(|e| ApiError::internal(format!("解析远端 catalog-delta JSON 失败: {e}")))?;
        let server_emits_reference_metas = raw_val.get("referenceMetas").is_some();
        let delta: CatalogDeltaSummary = serde_json::from_value(raw_val)
            .map_err(|e| ApiError::internal(format!("解析远端 catalog-delta JSON 失败: {e}")))?;

        generated_at = delta.generated_at.clone();
        let remote_node_id = delta.server_node_id.clone();
        let remote_node_name = delta.server_node_name.clone();
        preview_glbs = delta.preview_glbs.clone();
        let part_slots = delta.part_slots.clone();
        skill_manifest = delta.skill_manifest.clone();

        let st_upsert = Arc::clone(state);
        let (
            stubs_written,
            thumb_paths,
            batch_ref_active,
            unresolved_ref_metas,
            cleaned_thumb_ids,
            batch_warnings,
        ) = run_blocking(move || {
        // Reconcile remote deletions BEFORE upserting incoming delta rows so a variant
        // deleted-then-recreated under the same work_dir / (skin, name) deletes V_OLD first
        // and then cleanly inserts V_NEW with the remote UUID.
        let mut cleaned_thumb_ids: Vec<String> = Vec::new();
        let mut batch_warnings: Vec<String> = Vec::new();
        if !delta.deleted_variant_ids.is_empty() || !delta.deleted_commit_ids.is_empty() {
            let live_variant_ids: HashSet<&str> = delta
                .versions
                .iter()
                .map(|v| v.variant_id.as_str())
                .chain(delta.variants.iter().map(|v| v.id.as_str()))
                .collect();
            let live_commit_ids: HashSet<&str> =
                delta.versions.iter().map(|v| v.id.as_str()).collect();
            let del_commit_set: HashSet<&str> = delta
                .deleted_commit_ids
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !live_commit_ids.contains(*s))
                .collect();

            // Acquire storage write guard BEFORE engine mutex (consistent with service::delete_variant / gc_v2).
            let _io_write = st_upsert.acquire_storage_write()?;
            let pinned_hashes = st_upsert.active_pinned_hashes();
            let engine = st_upsert.lock_engine()?;
            let local_node_id = engine
                .get_edge_mirror_config()
                .map(|c| c.node_id)
                .unwrap_or_default();

            let mut candidate_vids: Vec<String> = Vec::new();
            let mut seen_candidate_vids: HashSet<String> = HashSet::new();
            for del_vid in &delta.deleted_variant_ids {
                let del_vid = del_vid.trim();
                if del_vid.is_empty() || live_variant_ids.contains(del_vid) {
                    continue;
                }
                if engine.db().get_variant(del_vid).is_ok()
                    && seen_candidate_vids.insert(del_vid.to_string())
                {
                    candidate_vids.push(del_vid.to_string());
                }
            }
            if !del_commit_set.is_empty() {
                let mut commit_matched_vids: HashSet<String> = HashSet::new();
                for cid in &del_commit_set {
                    if let Ok(local_v) = engine.db().get_version(cid) {
                        commit_matched_vids.insert(local_v.variant_id);
                    }
                }
                for local_vid in commit_matched_vids {
                    if live_variant_ids.contains(local_vid.as_str())
                        || seen_candidate_vids.contains(&local_vid)
                    {
                        continue;
                    }
                    let local_vers = match engine.db().list_versions(&local_vid) {
                        Ok(v) => v,
                        Err(e) => {
                            batch_warnings.push(format!(
                                "读取远端已删除提交所属模型 {local_vid} 本地提交失败: {e}"
                            ));
                            continue;
                        }
                    };
                    if !local_vers.is_empty()
                        && local_vers
                            .iter()
                            .all(|v| del_commit_set.contains(v.id.as_str()))
                        && seen_candidate_vids.insert(local_vid.clone())
                    {
                        candidate_vids.push(local_vid);
                    }
                }
            }

            let mut released_hashes: HashSet<String> = HashSet::new();
            let mut batch_unpin_ids: Vec<String> = Vec::new();
            for del_vid in &candidate_vids {
                let local_vers = match engine.db().list_versions(del_vid) {
                    Ok(v) => v,
                    Err(e) => {
                        batch_warnings.push(format!(
                            "读取远端已删除模型 {del_vid} 本地提交失败: {e}"
                        ));
                        continue;
                    }
                };
                // Protect only local-origin commits (empty or local node_id) that are not remote stubs
                // (consistent with push & LRU eviction guards); hydrated remote copies and auto-hydrated
                // reference sets are cleaned up when the remote deletes them.
                let has_protected_local = local_vers.iter().any(|v| {
                    v.sync_state != CommitSyncState::RemoteStub
                        && (v.origin_node_id.is_empty()
                            || (!local_node_id.is_empty() && v.origin_node_id == local_node_id))
                });
                if has_protected_local {
                    batch_warnings.push(format!(
                        "远端已删除模型 {del_vid}，但本地包含本地创建的提交，已跳过自动删除"
                    ));
                    continue;
                }
                let mut unpin_ids = vec![del_vid.clone()];
                if let Ok((aid, _)) = engine.db().resolve_asset_ids(del_vid) {
                    if !aid.is_empty() && aid != *del_vid {
                        unpin_ids.push(aid);
                    }
                }
                let var_hashes = engine
                    .db()
                    .list_variant_file_hashes(del_vid)
                    .unwrap_or_default();
                match engine.db().delete_variant_with_tombstone(del_vid, true, false) {
                    Ok(()) => {
                        released_hashes.extend(var_hashes);
                        batch_unpin_ids.extend(unpin_ids);
                        cleaned_thumb_ids.push(del_vid.clone());
                    }
                    Err(e) => {
                        batch_warnings.push(format!(
                            "清理远端已删除模型 {del_vid} 失败（已忽略，不中断同步）: {e}"
                        ));
                    }
                }
            }
            if !batch_unpin_ids.is_empty() {
                crate::service::unpin_mirror_asset_ids(&engine, &batch_unpin_ids);
            }
            if !cleaned_thumb_ids.is_empty() {
                if let Err(e) = engine.sweep_unreferenced_storage_with_options(
                    &pinned_hashes,
                    Some(&released_hashes),
                    vault_core::ORPHAN_DISK_GRACE,
                ) {
                    batch_warnings.push(format!("回收远端已删除模型本地缓存失败: {e}"));
                }
            }
        }

        let engine = st_upsert.lock_engine()?;
        let char_by_id: HashMap<String, String> = delta
            .characters
            .iter()
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        let skin_by_id: HashMap<String, (String, String)> = delta
            .skins
            .iter()
            .map(|s| (s.id.clone(), (s.name.clone(), s.character_id.clone())))
            .collect();
        let var_by_id: HashMap<String, &vault_core::Variant> =
            delta.variants.iter().map(|v| (v.id.clone(), v)).collect();
        let asset_by_var: HashMap<String, &vault_core::AssetRecord> = delta
            .assets
            .iter()
            .filter_map(|a| a.legacy_variant_id.as_ref().map(|vid| (vid.clone(), a)))
            .collect();

        let mut sorted_versions = delta.versions.clone();
        sorted_versions.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));

        let mut stubs_written: u64 = 0;
        let mut thumbs = Vec::new();
        let mut local_asset_by_remote_asset: HashMap<String, String> = HashMap::new();

        for ver in &sorted_versions {
            let local_summary = engine.db().get_variant_summary(&ver.variant_id).ok();
            let local_var = engine.db().get_variant(&ver.variant_id).ok();

            let (var_name, var_work_dir, var_tags, skin_name, char_name, remote_asset_opt) =
                if let Some(var) = var_by_id.get(&ver.variant_id) {
                    let (sk_name, char_id) = skin_by_id
                        .get(&var.skin_id)
                        .cloned()
                        .unwrap_or_else(|| {
                            local_summary
                                .as_ref()
                                .map(|ls| (ls.skin_name.clone(), String::new()))
                                .unwrap_or_else(|| ("默认".to_string(), String::new()))
                        });
                    let ch_name = char_by_id
                        .get(&char_id)
                        .cloned()
                        .or_else(|| local_summary.as_ref().map(|ls| ls.character_name.clone()))
                        .unwrap_or_else(|| "未分类".to_string());
                    (
                        var.name.clone(),
                        var.work_dir.clone(),
                        var.tags.clone(),
                        sk_name,
                        ch_name,
                        asset_by_var.get(&var.id).copied(),
                    )
                } else if let (Some(lv), Some(ls)) = (local_var.as_ref(), local_summary.as_ref()) {
                    (
                        lv.name.clone(),
                        lv.work_dir.clone(),
                        lv.tags.clone(),
                        ls.skin_name.clone(),
                        ls.character_name.clone(),
                        asset_by_var.get(&lv.id).copied(),
                    )
                } else {
                    continue;
                };

            let pending_entries: Vec<PendingCommitFileRecord> = delta
                .pending_files_by_commit
                .get(&ver.id)
                .cloned()
                .unwrap_or_default();
            let files: Vec<PlaceholderFileInput> = pending_entries
                .into_iter()
                .map(|p| PlaceholderFileInput {
                    rel_path: p.rel_path,
                    blake3_hash: p.blake3_hash,
                    raw_size: p.raw_size,
                    role: p.file_role,
                    layout: p.layout,
                    chunks: p.chunks,
                })
                .collect();

            if let Some(ref tp) = ver.thumbnail_path {
                if !tp.trim().is_empty() {
                    thumbs.push(tp.clone());
                }
            }
            let origin_id = if ver.origin_node_id.trim().is_empty() {
                remote_node_id.clone()
            } else {
                ver.origin_node_id.clone()
            };
            let origin_name = if ver.origin_node_name.trim().is_empty() {
                remote_node_name.clone()
            } else {
                ver.origin_node_name.clone()
            };

            let resolved_asset_id = remote_asset_opt.map(|a| a.id.clone()).or_else(|| {
                engine
                    .db()
                    .resolve_asset_ids(&ver.variant_id)
                    .ok()
                    .map(|(aid, _)| aid)
            });
            let preferred_variant_id = Some(ver.variant_id.clone());
            let resolved_asset_kind = remote_asset_opt.map(|a| a.kind.clone());

            if matches!(
                ver.sync_state,
                CommitSyncState::Placeholder | CommitSyncState::Uploading
            ) {
                let already_complete = engine
                    .db()
                    .get_version(&ver.id)
                    .map(|v| v.sync_state == CommitSyncState::Complete)
                    .unwrap_or(false);
                if !already_complete {
                    if let Ok(ph_res) =
                        engine.create_placeholder_commit(CreatePlaceholderCommitInput {
                            commit_id: ver.id.clone(),
                            asset_id: resolved_asset_id.clone(),
                            variant_id: preferred_variant_id.clone(),
                            character_name: char_name,
                            skin_name: Some(skin_name),
                            variant_name: Some(var_name),
                            variant_work_dir: Some(var_work_dir),
                            asset_kind: resolved_asset_kind,
                            variant_tags: var_tags,
                            branch_name: ver.branch_name.clone(),
                            expected_head_id: None,
                            parent_commit_ids: ver.parent_version_id.iter().cloned().collect(),
                            version_label: ver.version_label.clone(),
                            message: ver.message.clone(),
                            is_release: ver.is_release,
                            thumbnail_path: ver.thumbnail_path.clone(),
                            pmx_stats: ver.pmx_stats.clone(),
                            origin_node_id: origin_id,
                            origin_node_name: origin_name,
                            advance_branch_ref: false,
                            created_at: Some(ver.created_at.clone()),
                            files,
                        })
                    {
                        if let Some(ra) = remote_asset_opt {
                            local_asset_by_remote_asset
                                .insert(ra.id.clone(), ph_res.asset_id.clone());
                        }
                        if ver.sync_state == CommitSyncState::Uploading {
                            let _ = engine.update_placeholder_progress(
                                &ver.id,
                                PlaceholderProgressUpdate {
                                    uploaded_files: Some(ver.uploaded_files),
                                    uploaded_bytes: Some(ver.uploaded_bytes),
                                    uploaded_paths: Vec::new(),
                                    status_note: None,
                                },
                            );
                        }
                        stubs_written += 1;
                    }
                }
                continue;
            }

            if let Ok(upserted_ver) =
                engine.create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: ver.id.clone(),
                    asset_id: resolved_asset_id,
                    variant_id: preferred_variant_id,
                    character_name: char_name,
                    skin_name,
                    variant_name: var_name,
                    variant_work_dir: var_work_dir,
                    asset_kind: resolved_asset_kind,
                    variant_tags: var_tags,
                    branch_name: ver.branch_name.clone(),
                    parent_commit_ids: ver.parent_version_id.iter().cloned().collect(),
                    version_label: ver.version_label.clone(),
                    message: ver.message.clone(),
                    is_release: ver.is_release,
                    source_type: ver.source_type,
                    source_ref: ver.source_ref.clone(),
                    thumbnail_path: ver.thumbnail_path.clone(),
                    pmx_stats: ver.pmx_stats.clone(),
                    origin_node_id: origin_id,
                    origin_node_name: origin_name,
                    advance_branch_ref: false,
                    created_at: Some(ver.created_at.clone()),
                    files,
                })
            {
                if let Some(ra) = remote_asset_opt {
                    if let Ok((local_aid, _)) =
                        engine.db().resolve_asset_ids(&upserted_ver.variant_id)
                    {
                        local_asset_by_remote_asset.insert(ra.id.clone(), local_aid);
                    }
                }
                stubs_written += 1;
            }
        }

        if !delta.refs.is_empty() {
            for r in &delta.refs {
                let Ok(target_ver) = engine.db().get_version(&r.target_version_id) else {
                    continue;
                };
                let local_aid = local_asset_by_remote_asset
                    .get(&r.asset_id)
                    .cloned()
                    .or_else(|| {
                        engine
                            .db()
                            .resolve_asset_ids(&target_ver.variant_id)
                            .ok()
                            .map(|(aid, _)| aid)
                    })
                    .or_else(|| {
                        engine
                            .db()
                            .resolve_asset_ids(&r.asset_id)
                            .ok()
                            .map(|(aid, _)| aid)
                    });
                let Some(aid) = local_aid else {
                    continue;
                };
                if r.kind == vault_core::RefKind::Branch {
                    let _ = engine.db().advance_branch_ref(
                        &aid,
                        &r.name,
                        &r.target_version_id,
                        "mirror_catalog_delta",
                    );
                } else if engine
                    .db()
                    .get_ref(&aid, r.kind, &r.name)
                    .ok()
                    .flatten()
                    .is_none()
                {
                    let _ = engine.db().insert_ref_record(
                        &aid,
                        r.kind,
                        &r.name,
                        &r.target_version_id,
                        r.is_protected,
                        "mirror_catalog_delta",
                    );
                }
            }
        } else {
            for ver in &sorted_versions {
                if let Ok(local_v) = engine.db().get_version(&ver.id) {
                    if let Ok((aid, _)) = engine.db().resolve_asset_ids(&local_v.variant_id) {
                        let _ = engine.db().advance_branch_ref(
                            &aid,
                            &local_v.branch_name,
                            &local_v.id,
                            "mirror_catalog_delta_fallback",
                        );
                    }
                }
            }
        }

        let mut batch_ref_active: HashMap<String, String> = HashMap::new();
        let mut unresolved_ref_metas: usize = 0;
        if include_references {
            // Ensure every remote kind='reference' asset exists locally with kind='reference'
            // (covers assets that already existed with kind='model' as well as 0-version sets).
            for a in delta.assets.iter().filter(|a| a.kind == "reference") {
                let mut local_aid_opt = local_asset_by_remote_asset
                    .get(&a.id)
                    .cloned()
                    .or_else(|| {
                        engine
                            .db()
                            .resolve_asset_ids(&a.id)
                            .ok()
                            .map(|(aid, _)| aid)
                    })
                    .or_else(|| {
                        a.legacy_variant_id.as_deref().and_then(|vid| {
                            engine
                                .db()
                                .resolve_asset_ids(vid)
                                .ok()
                                .map(|(aid, _)| aid)
                        })
                    });

                let remote_var = a
                    .legacy_variant_id
                    .as_ref()
                    .and_then(|vid| var_by_id.get(vid))
                    .copied();

                if local_aid_opt.is_none() {
                    if let Some(rv) = remote_var {
                        let (sk_name, char_id) = skin_by_id
                            .get(&rv.skin_id)
                            .cloned()
                            .unwrap_or_else(|| ("参考图集".to_string(), String::new()));
                        let ch_name = char_by_id
                            .get(&char_id)
                            .cloned()
                            .unwrap_or_else(|| "_参考图库".to_string());
                        if let Ok(ch) = engine.db().upsert_character(&ch_name, None, None, None) {
                            if let Ok(sk) =
                                engine.db().upsert_skin(&ch.id, &sk_name, None, None)
                            {
                                if let Ok(local_v) = engine.db().upsert_variant_with_id(
                                    Some(rv.id.as_str()),
                                    &sk.id,
                                    &rv.name,
                                    &rv.work_dir,
                                    rv.thumbnail_path.as_deref(),
                                    Some(&rv.tags),
                                    None,
                                    None,
                                    None,
                                ) {
                                    let now = Utc::now().to_rfc3339();
                                    let asset_name = if a.name.trim().is_empty() {
                                        rv.name.as_str()
                                    } else {
                                        a.name.as_str()
                                    };
                                    let _ = engine.db().connection().execute(
                                        "INSERT OR IGNORE INTO assets (id, kind, name, legacy_variant_id, origin, status, workspace_id, created_at, updated_at)
                                         VALUES (?1, 'reference', ?2, ?3, 'sync', 'active', NULL, ?4, ?4)",
                                        [
                                            a.id.as_str(),
                                            asset_name,
                                            local_v.id.as_str(),
                                            now.as_str(),
                                        ],
                                    );
                                    local_aid_opt = engine
                                        .db()
                                        .resolve_asset_ids(&local_v.id)
                                        .ok()
                                        .map(|(aid, _)| aid)
                                        .or_else(|| Some(a.id.clone()));
                                }
                            }
                        }
                    }
                }

                if let Some(local_aid) = local_aid_opt {
                    let _ = engine.db().set_asset_kind(&local_aid, "reference");
                    if !a.name.trim().is_empty() {
                        let now = Utc::now().to_rfc3339();
                        let _ = engine.db().connection().execute(
                            "UPDATE assets SET name = ?1, updated_at = ?2 WHERE id = ?3 AND name != ?1",
                            [a.name.trim(), now.as_str(), local_aid.as_str()],
                        );
                    }
                    if let Some(vid) = engine
                        .db()
                        .resolve_asset_ids(&local_aid)
                        .ok()
                        .and_then(|(_, v)| v)
                    {
                        if let (Ok(local_var), Some(rv)) = (engine.db().get_variant(&vid), remote_var)
                        {
                            if local_var.tags != rv.tags {
                                let _ = engine.db().update_variant_metadata(
                                    &vid,
                                    UpdateVariantInput {
                                        tags: Some(rv.tags.clone()),
                                        ..Default::default()
                                    },
                                );
                            }
                            let rem_active = rv
                                .active_version_id
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            if let Some(ra_id) = rem_active {
                                batch_ref_active.insert(vid.clone(), ra_id.to_string());
                                if engine.db().get_version(ra_id).is_ok()
                                    && local_var.active_version_id.as_deref() != Some(ra_id)
                                {
                                    let _ = engine.db().update_variant_active_version(
                                        &vid,
                                        Some(ra_id),
                                        None,
                                        rv.thumbnail_path.as_deref(),
                                    );
                                }
                            }
                            // Keep cover slots in sync with authoritative remote covers so
                            // replaced/deleted images never leave stale thumbnails behind.
                            let rem_thumb = rv
                                .thumbnail_path
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            let rem_sec = rv
                                .secondary_thumbnail_path
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            let loc_thumb = local_var
                                .thumbnail_path
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            let loc_sec = local_var
                                .secondary_thumbnail_path
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            if rem_active.is_some() {
                                if loc_thumb != rem_thumb {
                                    if let Some(tp) = rem_thumb {
                                        let _ = engine.db().update_variant_thumbnail(&vid, tp);
                                    } else {
                                        let _ = engine.db().clear_variant_primary_thumbnail(&vid);
                                    }
                                }
                                if loc_sec != rem_sec {
                                    let _ = engine
                                        .db()
                                        .update_variant_secondary_thumbnail(&vid, rem_sec);
                                }
                            } else {
                                if loc_thumb.is_none() {
                                    if let Some(tp) = rem_thumb {
                                        let _ = engine.db().update_variant_thumbnail(&vid, tp);
                                    }
                                }
                                if loc_sec.is_none() {
                                    if let Some(stp) = rem_sec {
                                        let _ = engine
                                            .db()
                                            .update_variant_secondary_thumbnail(&vid, Some(stp));
                                    }
                                }
                            }
                        }
                    }
                    local_asset_by_remote_asset.insert(a.id.clone(), local_aid);
                }
            }

            for rm in &delta.reference_metas {
                let local_aid = local_asset_by_remote_asset
                    .get(&rm.asset_id)
                    .cloned()
                    .or_else(|| {
                        engine
                            .db()
                            .resolve_asset_ids(&rm.asset_id)
                            .ok()
                            .map(|(aid, _)| aid)
                    });
                let Some(aid) = local_aid else {
                    unresolved_ref_metas = unresolved_ref_metas.saturating_add(1);
                    continue;
                };
                // Skip no-op writes to avoid bumping reference_meta.updated_at on every incremental poll.
                let unchanged = engine
                    .db()
                    .get_reference_meta(&aid)
                    .ok()
                    .flatten()
                    .map(|cur| {
                        cur.ref_type == rm.ref_type.trim()
                            && cur.character_name == rm.character_name.trim()
                            && cur.skin_name == rm.skin_name.trim()
                            && cur.notes == rm.notes.trim()
                    })
                    .unwrap_or(false);
                if !unchanged {
                    let _ = engine.db().upsert_reference_meta(
                        &aid,
                        &rm.ref_type,
                        &rm.character_name,
                        &rm.skin_name,
                        &rm.notes,
                    );
                }
            }
        }

        if !part_slots.is_empty() {
            let mut merged = engine.db().get_part_slot_registry().unwrap_or_default();
            let mut changed = false;
            for incoming in part_slots {
                if !merged.iter().any(|s| s.key == incoming.key) {
                    merged.push(incoming);
                    changed = true;
                }
            }
            if changed {
                let _ = engine.db().save_part_slot_registry(&merged);
            }
        }

        Ok((
            stubs_written,
            thumbs,
            batch_ref_active,
            unresolved_ref_metas,
            cleaned_thumb_ids,
            batch_warnings,
        ))
    })
    .await?;

        for del_vid in &cleaned_thumb_ids {
            state.remove_cached_variant_thumbnails(del_vid);
        }
        warnings.extend(batch_warnings);

        total_stubs_written = total_stubs_written.saturating_add(stubs_written);
        all_thumb_paths.extend(thumb_paths);
        synced_ref_active_versions.extend(batch_ref_active);

        if include_references && !use_all_references && unresolved_ref_metas > 0 && attempt == 0 {
            use_all_references = true;
            continue;
        }
        references_backfilled_ok =
            include_references && use_all_references && server_emits_reference_metas;
        break;
    }

    Ok(AppliedCatalogDelta {
        generated_at,
        stubs_written: total_stubs_written,
        thumb_paths: all_thumb_paths,
        preview_glbs,
        skill_manifest,
        synced_ref_active_versions,
        references_backfilled_ok,
        warnings,
    })
}

async fn fetch_remote_skill_manifest(
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    local_node: Option<&LocalNodeIdentity>,
    logs: &mut Vec<(String, String)>,
) -> Option<Vec<vault_core::SkillManifestEntry>> {
    let mut req = apply_mirror_auth(
        client.get(format!("{remote_url}/api/v2/skills/manifest")),
        auth,
    );
    if let Some(node) = local_node {
        req = apply_node_identity_headers(req, node);
    }
    match req.send().await {
        Ok(r) => {
            let status = r.status();
            let code = status.as_u16();
            let ct = r
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let final_url = r.url().to_string();
            let is_html = ct.to_ascii_lowercase().contains("text/html");
            if status.is_success() && !is_html && !is_cf_access_url(&final_url) {
                r.json::<vault_core::SkillManifestResponse>()
                    .await
                    .ok()
                    .map(|m| m.skills)
            } else {
                let preview = r
                    .bytes()
                    .await
                    .map(|b| preview_utf8(&b, 4096))
                    .unwrap_or_default();
                if let Some(cf_msg) =
                    detect_cloudflare_access_block(code, &ct, &final_url, &preview)
                {
                    logs.push(("warn".to_string(), cf_msg));
                } else if !matches!(code, 404 | 405 | 501) {
                    logs.push((
                        "warn".to_string(),
                        format!("获取远端技能清单返回 HTTP {code}"),
                    ));
                }
                None
            }
        }
        Err(e) => {
            logs.push(("warn".to_string(), format!("获取远端技能清单失败: {e}")));
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn sync_push_skills_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    node_name: &str,
    local_node: Option<&LocalNodeIdentity>,
    remote_manifest: &[vault_core::SkillManifestEntry],
    baselines: &mut HashMap<String, SyncedSkillBaseline>,
    logs: &mut Vec<(String, String)>,
    transfer_task_id: Option<&str>,
) -> (u64, bool) {
    let st = Arc::clone(state);
    let local_manifest = match run_blocking(move || {
        let engine = st.lock_engine()?;
        Ok(engine.get_skills_manifest(None)?.skills)
    })
    .await
    {
        Ok(m) => m,
        Err(_) => return (0, false),
    };

    if local_manifest.is_empty() {
        return (0, false);
    }

    let remote_by_slug: HashMap<&str, &vault_core::SkillManifestEntry> = remote_manifest
        .iter()
        .map(|s| (s.slug.as_str(), s))
        .collect();

    let mut pushed: u64 = 0;
    let mut baselines_changed = false;

    // Push strictly ONE skill per HTTP request (bounded RAM on 1 GiB ARM64 NAS) with 3-way conflict guard
    for local in local_manifest {
        let remote_opt = remote_by_slug.get(local.slug.as_str()).copied();
        let base_opt = baselines.get(&local.slug).cloned();

        if let Some(remote) = remote_opt {
            if remote.content_hash == local.content_hash {
                let needs_update = base_opt
                    .as_ref()
                    .map(|b| {
                        b.content_hash != remote.content_hash
                            || b.revision_no != remote.current_revision_no
                    })
                    .unwrap_or(true);
                if needs_update {
                    baselines.insert(
                        local.slug.clone(),
                        SyncedSkillBaseline {
                            revision_no: remote.current_revision_no,
                            content_hash: remote.content_hash.clone(),
                        },
                    );
                    baselines_changed = true;
                }
                continue;
            }
        }

        // Decide whether local is safe to push and which optimistic concurrency guard to send
        let (expected_rev, expected_hash): (Option<u64>, Option<String>) = match (remote_opt, base_opt) {
            (Some(_remote), Some(base)) => {
                if base.content_hash == local.content_hash {
                    // Local is UNCHANGED since last sync while remote moved ahead (r1 -> r2): NEVER overwrite remote!
                    continue;
                }
                // Local changed since baseline: guard against concurrent remote edits via last-synced baseline!
                (Some(base.revision_no), Some(base.content_hash))
            }
            (Some(remote), None) => {
                // No prior baseline on this node: never push stale/older local over newer Primary NAS
                if remote.current_revision_no > local.current_revision_no
                    || (remote.current_revision_no == local.current_revision_no
                        && remote.updated_at >= local.updated_at)
                {
                    continue;
                }
                (
                    Some(remote.current_revision_no),
                    Some(remote.content_hash.clone()),
                )
            }
            (None, _) => {
                // Brand-new local-only skill: guard with expectedRevisionNo = 0
                (Some(0), None)
            }
        };

        // Load only this single skill's files immediately before POST
        let st_one = Arc::clone(state);
        let slug_load = local.slug.clone();
        let files_meta = local.files.clone();
        let files_json = match run_blocking(move || {
            let engine = st_one.lock_engine()?;
            let mut out = Vec::with_capacity(files_meta.len());
            for f in &files_meta {
                let bytes = match engine.read_skill_file_bytes(&slug_load, &f.rel_path) {
                    Ok((_, b)) => b,
                    Err(_) => continue,
                };
                if f.is_text {
                    if let Ok(txt) = String::from_utf8(bytes.clone()) {
                        out.push(serde_json::json!({
                            "relPath": f.rel_path,
                            "blake3Hash": f.blake3_hash,
                            "rawSize": f.raw_size,
                            "contentText": txt,
                            "mimeType": f.mime_type,
                            "isText": true,
                            "isExecutable": f.is_executable,
                        }));
                        continue;
                    }
                }
                out.push(serde_json::json!({
                    "relPath": f.rel_path,
                    "blake3Hash": f.blake3_hash,
                    "rawSize": f.raw_size,
                    "contentBase64": base64_encode(&bytes),
                    "mimeType": f.mime_type,
                    "isText": false,
                    "isExecutable": f.is_executable,
                }));
            }
            Ok(out)
        })
        .await
        {
            Ok(v) if !v.is_empty() => v,
            _ => continue,
        };

        let mut skill_item = serde_json::json!({
            "slug": local.slug,
            "scope": local.scope,
            "files": files_json,
        });
        if let Some(obj) = skill_item.as_object_mut() {
            if let Some(rev) = expected_rev {
                obj.insert("expectedRevisionNo".to_string(), serde_json::json!(rev));
            }
            if let Some(ref h) = expected_hash {
                obj.insert("expectedContentHash".to_string(), serde_json::json!(h));
            }
        }

        let payload_vec = match serde_json::to_vec(&serde_json::json!({
            "sourceNode": node_name,
            "force": false,
            "skills": [skill_item],
        })) {
            Ok(v) => v,
            Err(e) => {
                logs.push((
                    "warn".to_string(),
                    format!("序列化技能 {} 推送负载失败: {e}", local.slug),
                ));
                continue;
            }
        };

        let mut push_req = apply_mirror_auth(
            client
                .post(format!("{remote_url}/api/v2/skills/sync/push"))
                .header(reqwest::header::CONTENT_TYPE, "application/json"),
            auth,
        );
        if let Some(node) = local_node {
            push_req = apply_node_identity_headers(push_req, node);
        }
        push_req = crate::transfer_telemetry::with_counting_upload_body(
            push_req,
            payload_vec,
            Arc::clone(&state.transfers),
            transfer_task_id.map(ToOwned::to_owned),
        );
        match push_req.send().await {
            Ok(r) if r.status().is_success() => {
                if let Ok(val) = r.json::<serde_json::Value>().await {
                    if let Some(item) = val
                        .get("results")
                        .and_then(|a| a.as_array())
                        .and_then(|a| a.first())
                    {
                        let st_str = item.get("status").and_then(|s| s.as_str()).unwrap_or("");
                        if st_str == "pushed" || st_str == "unchanged" {
                            if st_str == "pushed" {
                                pushed += 1;
                            }
                            let new_rev = item
                                .get("revisionNo")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(local.current_revision_no);
                            let new_hash = item
                                .get("contentHash")
                                .and_then(|v| v.as_str())
                                .map(ToOwned::to_owned)
                                .unwrap_or_else(|| local.content_hash.clone());
                            baselines.insert(
                                local.slug.clone(),
                                SyncedSkillBaseline {
                                    revision_no: new_rev,
                                    content_hash: new_hash,
                                },
                            );
                            baselines_changed = true;
                        }
                    }
                }
            }
            Ok(r) if r.status().as_u16() == 409 => {
                logs.push((
                    "warn".to_string(),
                    format!(
                        "技能 {} 存在并发冲突（409 SKILL_CONFLICT），已跳过推送以避免覆盖远端新版本",
                        local.slug
                    ),
                ));
            }
            Ok(r) => {
                let code = r.status().as_u16();
                if !matches!(code, 404 | 405 | 501) {
                    logs.push((
                        "warn".to_string(),
                        format!("推送技能 {} 到远端返回 HTTP {code}", local.slug),
                    ));
                }
            }
            Err(e) => {
                logs.push((
                    "warn".to_string(),
                    format!("推送技能 {} 失败: {e}", local.slug),
                ));
            }
        }
    }

    (pushed, baselines_changed)
}

fn record_dl_bytes(state: &AppState, sync_tid: Option<&str>, bytes: u64) {
    if bytes == 0 {
        return;
    }
    if let Some(tid) = sync_tid {
        state.transfers.record_task_download_bytes(tid, bytes);
    } else {
        state.transfers.record_download_bytes(bytes);
    }
}

fn update_skill_pull_progress(
    state: &AppState,
    sync_tid: Option<&str>,
    completed_files: u64,
    total_files: u64,
    total_bytes: u64,
    msg: &str,
) {
    let Some(tid) = sync_tid else {
        return;
    };
    let progress = if total_files == 0 {
        1.0
    } else {
        (completed_files as f64 / total_files as f64).clamp(0.0, 1.0)
    };
    state.transfers.update_task(
        tid,
        Some("skills"),
        Some(msg),
        Some(progress),
        None,
        Some(Some(total_bytes)),
        Some(completed_files),
        Some(Some(total_files)),
    );
}

#[allow(clippy::too_many_arguments)]
async fn sync_pull_skills_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    node_name: &str,
    local_node: Option<&LocalNodeIdentity>,
    remote_manifest: Vec<vault_core::SkillManifestEntry>,
    pull_only_mode: bool,
    sync_tid: Option<&str>,
    baselines: &mut HashMap<String, SyncedSkillBaseline>,
    logs: &mut Vec<(String, String)>,
) -> (u64, bool) {
    let st_local = Arc::clone(state);
    let (local_hashes, cas) = match run_blocking(move || {
        let cas = st_local.cas_snapshot()?;
        let engine = st_local.lock_engine()?;
        let m = engine.get_skills_manifest(None)?;
        let hashes: HashMap<String, String> = m
            .skills
            .into_iter()
            .map(|s| (s.slug, s.content_hash))
            .collect();
        Ok((hashes, cas))
    })
    .await
    {
        Ok(pair) => pair,
        Err(e) => {
            logs.push((
                "warn".to_string(),
                format!("读取本地技能清单失败，跳过拉取: {}", e.message),
            ));
            return (0, false);
        }
    };

    let mut baselines_changed = false;
    let mut skills_to_pull: Vec<vault_core::SkillManifestEntry> = Vec::new();

    for entry in remote_manifest {
        let local_hash_opt = local_hashes.get(&entry.slug);
        if local_hash_opt.map(String::as_str) == Some(entry.content_hash.as_str()) {
            let needs_update = baselines
                .get(&entry.slug)
                .map(|b| {
                    b.content_hash != entry.content_hash
                        || b.revision_no != entry.current_revision_no
                })
                .unwrap_or(true);
            if needs_update {
                baselines.insert(
                    entry.slug.clone(),
                    SyncedSkillBaseline {
                        revision_no: entry.current_revision_no,
                        content_hash: entry.content_hash.clone(),
                    },
                );
                baselines_changed = true;
            }
            continue;
        }

        // In bidirectional mode, protect unpushed local edits on 3-way conflict (both sides changed since baseline)
        if !pull_only_mode {
            if let (Some(local_h), Some(base)) = (local_hash_opt, baselines.get(&entry.slug)) {
                if local_h != &base.content_hash && entry.content_hash != base.content_hash {
                    logs.push((
                        "warn".to_string(),
                        format!(
                            "技能 {} 本远双方均有修改（3-way 冲突），已跳过拉取覆盖本地改动",
                            entry.slug
                        ),
                    ));
                    continue;
                }
            }
        }

        if !is_valid_skill_slug(&entry.slug) {
            logs.push((
                "warn".to_string(),
                format!("技能清单包含非法 slug '{}'，已跳过拉取", entry.slug),
            ));
            continue;
        }
        if entry.files.is_empty() {
            continue;
        }
        if entry.files.iter().any(|f| !is_valid_blake3_hex(&f.blake3_hash)) {
            logs.push((
                "warn".to_string(),
                format!("技能 {} 清单包含非法 BLAKE3 哈希，已跳过拉取", entry.slug),
            ));
            continue;
        }
        skills_to_pull.push(entry);
    }

    if skills_to_pull.is_empty() {
        return (0, baselines_changed);
    }

    // Deduplicate all unique file hashes across skills to pull and check local CAS FIRST.
    let mut unique_refs: HashMap<String, (String, String, u64)> = HashMap::new();
    for entry in &skills_to_pull {
        for f in &entry.files {
            let h = f.blake3_hash.trim().to_ascii_lowercase();
            unique_refs
                .entry(h)
                .or_insert_with(|| (entry.slug.clone(), f.rel_path.clone(), f.raw_size));
        }
    }

    let candidate_hashes: Vec<String> = unique_refs.keys().cloned().collect();
    let cas_check = cas.clone();
    let cached_hashes: HashSet<String> = run_blocking(move || {
        let mut present = HashSet::new();
        for h in candidate_hashes {
            if cas_check.locate_existing_blob(&h).ok().flatten().is_some() {
                present.insert(h);
            }
        }
        Ok(present)
    })
    .await
    .unwrap_or_default();

    let mut remaining_missing: HashMap<String, (String, String, u64)> = unique_refs
        .into_iter()
        .filter(|(h, _)| !cached_hashes.contains(h))
        .collect();

    let total_missing_files = remaining_missing.len() as u64;
    let total_missing_bytes: u64 = remaining_missing.values().map(|(_, _, sz)| *sz).sum();
    let mut completed_files: u64 = 0;

    if total_missing_files > 0 {
        update_skill_pull_progress(
            state,
            sync_tid,
            0,
            total_missing_files,
            total_missing_bytes,
            &format!(
                "正在批量拉取 {} 个技能文件（{} 个技能，本地已命中 {} 块）...",
                total_missing_files,
                skills_to_pull.len(),
                cached_hashes.len()
            ),
        );

        // Build bounded batches (<= 1024 hashes and <= 24 MiB raw payload) for fast ZIP bundle endpoint.
        let mut batches: Vec<Vec<String>> = Vec::new();
        let mut cur_batch: Vec<String> = Vec::new();
        let mut cur_raw_bytes: u64 = 0;
        let mut missing_sorted: Vec<(String, u64)> = remaining_missing
            .iter()
            .map(|(h, (_, _, sz))| (h.clone(), *sz))
            .collect();
        missing_sorted.sort_by(|a, b| a.0.cmp(&b.0));

        for (hash, raw_sz) in missing_sorted {
            if raw_sz > SKILL_PULL_BUNDLE_MAX_RAW_BYTES {
                // Large single files bypass ZIP bundle and stream directly in concurrent fallback.
                continue;
            }
            if !cur_batch.is_empty()
                && (cur_batch.len() >= SKILL_PULL_BUNDLE_MAX_HASHES
                    || cur_raw_bytes.saturating_add(raw_sz) > SKILL_PULL_BUNDLE_MAX_RAW_BYTES)
            {
                batches.push(std::mem::take(&mut cur_batch));
                cur_raw_bytes = 0;
            }
            cur_batch.push(hash);
            cur_raw_bytes = cur_raw_bytes.saturating_add(raw_sz);
        }
        if !cur_batch.is_empty() {
            batches.push(cur_batch);
        }

        // Fast Path: POST /api/v2/skills/sync/bundle
        for batch in batches {
            let expected_set: HashSet<String> = batch.iter().cloned().collect();
            let expected_sizes: HashMap<String, u64> = batch
                .iter()
                .filter_map(|h| remaining_missing.get(h).map(|(_, _, sz)| (h.clone(), *sz)))
                .collect();
            let mut req = apply_mirror_auth(
                client
                    .post(format!("{remote_url}/api/v2/skills/sync/bundle"))
                    .header(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER, "1")
                    .json(&serde_json::json!({ "hashes": batch, "acceptZstdEntries": true })),
                auth,
            );
            if let Some(node) = local_node {
                req = apply_node_identity_headers(req, node);
            }
            let mut resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    logs.push((
                        "warn".to_string(),
                        format!("批量技能包请求失败，回退至并发单文件拉取: {e}"),
                    ));
                    break;
                }
            };
            let code = resp.status().as_u16();
            if matches!(code, 404 | 405 | 501) {
                break;
            }
            let resp_ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let final_url = resp.url().to_string();
            if !resp.status().is_success()
                || resp_ct.to_ascii_lowercase().contains("text/html")
                || is_cf_access_url(&final_url)
            {
                logs.push((
                    "warn".to_string(),
                    format!("批量技能包返回 HTTP {code}，回退至并发单文件拉取"),
                ));
                break;
            }

            let staging_dir = cas.staging_dir();
            if fs::create_dir_all(&staging_dir).is_err() {
                break;
            }
            let tmp_path =
                staging_dir.join(format!(".tmp-skill-pull-{}.zip", Uuid::new_v4()));
            let tmp_guard = MirrorTempFileGuard(tmp_path.clone());
            let mut zip_writer = match File::create(&tmp_path) {
                Ok(f) => BufWriter::with_capacity(128 * 1024, f),
                Err(_) => break,
            };
            let mut dl_ok = true;
            let mut zip_written: u64 = 0;
            loop {
                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if chunk.is_empty() {
                            continue;
                        }
                        zip_written = zip_written.saturating_add(chunk.len() as u64);
                        if zip_written > SKILL_PULL_BUNDLE_MAX_ZIP_BYTES {
                            dl_ok = false;
                            logs.push((
                                "warn".to_string(),
                                "批量技能包超过大小上限，已中断并回退".to_string(),
                            ));
                            break;
                        }
                        record_dl_bytes(state, sync_tid, chunk.len() as u64);
                        if zip_writer.write_all(&chunk).is_err() {
                            dl_ok = false;
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        dl_ok = false;
                        logs.push((
                            "warn".to_string(),
                            format!("批量技能包下载中断，回退至并发单文件拉取: {e}"),
                        ));
                        break;
                    }
                }
            }
            if !dl_ok || zip_writer.flush().is_err() {
                drop(zip_writer);
                drop(tmp_guard);
                break;
            }
            drop(zip_writer);

            // Extract & strictly verify BLAKE3 for every entry before writing to local CAS.
            let st_extract = Arc::clone(state);
            let extract_path = tmp_path.clone();
            let extract_res = run_blocking(move || {
                extract_verified_skill_bundle_zip(
                    &st_extract,
                    &extract_path,
                    expected_set,
                    &expected_sizes,
                )
            })
            .await;
            drop(tmp_guard);

            match extract_res {
                Ok((verified, warnings)) => {
                    for w in warnings {
                        logs.push(("warn".to_string(), w));
                    }
                    for h in verified {
                        if remaining_missing.remove(&h).is_some() {
                            completed_files = completed_files.saturating_add(1);
                        }
                    }
                    update_skill_pull_progress(
                        state,
                        sync_tid,
                        completed_files,
                        total_missing_files,
                        total_missing_bytes,
                        &format!(
                            "正在拉取技能文件 ({completed_files}/{total_missing_files})..."
                        ),
                    );
                }
                Err(e) => {
                    logs.push((
                        "warn".to_string(),
                        format!("解包批量技能包失败，回退至并发单文件拉取: {}", e.message),
                    ));
                    break;
                }
            }
        }

        // Graceful Concurrent Fallback: Semaphore(8) + JoinSet for 404/405 servers or omitted/oversized blobs.
        if !remaining_missing.is_empty() {
            let sem = Arc::new(Semaphore::new(SKILL_PULL_FALLBACK_CONCURRENCY));
            let completed_atomic = Arc::new(AtomicU64::new(completed_files));
            let mut join_set: JoinSet<Result<String, String>> = JoinSet::new();

            for (hash, (slug, rel_path, _raw_sz)) in remaining_missing.drain() {
                let st_one = Arc::clone(state);
                let client_one = client.clone();
                let url_base = remote_url.to_string();
                let auth_one = auth.clone();
                let node_one = local_node.cloned();
                let sem_one = Arc::clone(&sem);
                let tid_one = sync_tid.map(ToOwned::to_owned);
                let comp_one = Arc::clone(&completed_atomic);

                join_set.spawn(async move {
                    let _permit = sem_one
                        .acquire_owned()
                        .await
                        .map_err(|_| format!("技能并发拉取信号量关闭 ({hash})"))?;
                    let qpath = urlencoded(&rel_path);
                    let mut req = apply_mirror_auth(
                        client_one.get(format!("{url_base}/api/v2/skills/{slug}/file?path={qpath}")),
                        &auth_one,
                    );
                    if let Some(ref node) = node_one {
                        req = apply_node_identity_headers(req, node);
                    }
                    let mut resp = req
                        .send()
                        .await
                        .map_err(|e| format!("拉取技能文件 {slug}/{rel_path} 失败: {e}"))?;
                    let final_url = resp.url().to_string();
                    if !resp.status().is_success() || is_cf_access_url(&final_url) {
                        return Err(format!(
                            "拉取技能文件 {slug}/{rel_path} 返回 HTTP {}",
                            resp.status().as_u16()
                        ));
                    }

                    let mut bytes: Vec<u8> = Vec::new();
                    loop {
                        match resp.chunk().await {
                            Ok(Some(chunk)) => {
                                if chunk.is_empty() {
                                    continue;
                                }
                                if bytes.len() as u64 + chunk.len() as u64
                                    > SKILL_PULL_FALLBACK_MAX_FILE_BYTES
                                {
                                    return Err(format!(
                                        "技能文件 {slug}/{rel_path} 超过单文件大小上限"
                                    ));
                                }
                                record_dl_bytes(&st_one, tid_one.as_deref(), chunk.len() as u64);
                                bytes.extend_from_slice(&chunk);
                            }
                            Ok(None) => break,
                            Err(e) => {
                                return Err(format!("读取技能文件 {slug}/{rel_path} 失败: {e}"));
                            }
                        }
                    }

                    let st_put = Arc::clone(&st_one);
                    let h_put = hash.clone();
                    let put_res = run_blocking(move || {
                        let _ = st_put.put_verified_blob(&h_put, &bytes)?;
                        Ok(())
                    })
                    .await;
                    match put_res {
                        Ok(()) => {
                            let done = comp_one.fetch_add(1, Ordering::Relaxed) + 1;
                            update_skill_pull_progress(
                                &st_one,
                                tid_one.as_deref(),
                                done,
                                total_missing_files,
                                total_missing_bytes,
                                &format!(
                                    "正在并发拉取技能文件 ({done}/{total_missing_files})..."
                                ),
                            );
                            Ok(hash)
                        }
                        Err(e) => Err(format!(
                            "技能文件 {slug}/{rel_path} ({hash}) BLAKE3 校验失败: {}",
                            e.message
                        )),
                    }
                });
            }

            while let Some(joined) = join_set.join_next().await {
                match joined {
                    Ok(Ok(_hash)) => {}
                    Ok(Err(warn_msg)) => logs.push(("warn".to_string(), warn_msg)),
                    Err(e) => logs.push(("warn".to_string(), format!("技能拉取任务异常: {e}"))),
                }
            }
            completed_files = completed_atomic.load(Ordering::Relaxed);
        }
    }

    // Commit each skill strictly referencing verified blobs in local CAS (zero redundant RAM copies!).
    let mut pulled: u64 = 0;
    for entry in skills_to_pull {
        let files: Vec<SkillFileInput> = entry
            .files
            .iter()
            .map(|f| SkillFileInput {
                rel_path: f.rel_path.clone(),
                blake3_hash: Some(f.blake3_hash.trim().to_ascii_lowercase()),
                raw_size: Some(f.raw_size),
                content_text: None,
                content_bytes: None,
                mime_type: Some(f.mime_type.clone()),
                is_text: Some(f.is_text),
                is_executable: f.is_executable,
            })
            .collect();

        let st_put = Arc::clone(state);
        let slug = entry.slug.clone();
        let scope = entry.scope.clone();
        let nn = node_name.to_string();
        match run_blocking(move || {
            let engine = st_put.lock_engine()?;
            let res = engine.upsert_skill_revision(UpsertSkillRevisionInput {
                slug,
                scope: Some(scope),
                name: None,
                description: None,
                changelog: Some("edge-mirror pull".to_string()),
                source_node: Some(nn),
                expected_revision_no: None,
                expected_content_hash: None,
                force: true,
                files,
            })?;
            Ok(res)
        })
        .await
        {
            Ok(res) if res.status == SkillPushStatus::NeedsBlobs => {
                logs.push((
                    "warn".to_string(),
                    format!(
                        "拉取技能 {} 缺少 {} 个已校验文件块，已跳过提交",
                        entry.slug,
                        res.missing_blobs.len()
                    ),
                ));
            }
            Ok(res) => {
                if res.status == SkillPushStatus::Pushed {
                    pulled += 1;
                }
                baselines.insert(
                    entry.slug.clone(),
                    SyncedSkillBaseline {
                        revision_no: entry.current_revision_no,
                        content_hash: entry.content_hash.clone(),
                    },
                );
                baselines_changed = true;
            }
            Err(e) => logs.push((
                "warn".to_string(),
                format!("拉取技能 {} 失败: {}", entry.slug, e.message),
            )),
        }
    }
    let _ = completed_files;
    (pulled, baselines_changed)
}

struct BundleExtractLimits {
    max_entry_bytes: u64,
    max_total_extracted_bytes: u64,
    label: &'static str,
}

fn extract_verified_skill_bundle_zip(
    state: &AppState,
    zip_path: &FsPath,
    expected_set: HashSet<String>,
    expected_sizes: &HashMap<String, u64>,
) -> Result<(Vec<String>, Vec<String>), ApiError> {
    extract_verified_bundle_zip_with_limits(
        state,
        zip_path,
        expected_set,
        expected_sizes,
        BundleExtractLimits {
            max_entry_bytes: SKILL_PULL_BUNDLE_MAX_ENTRY_BYTES,
            max_total_extracted_bytes: SKILL_PULL_BUNDLE_MAX_TOTAL_EXTRACTED_BYTES,
            label: "技能",
        },
    )
}

fn extract_verified_bundle_zip_with_limits(
    state: &AppState,
    zip_path: &FsPath,
    mut expected_set: HashSet<String>,
    expected_sizes: &HashMap<String, u64>,
    limits: BundleExtractLimits,
) -> Result<(Vec<String>, Vec<String>), ApiError> {
    let label = limits.label;
    let file = File::open(zip_path)
        .map_err(|e| ApiError::internal(format!("打开{label}包失败: {e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| ApiError::internal(format!("解析{label} ZIP 包失败: {e}")))?;
    let mut verified: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut total_extracted: u64 = 0;
    let mut total_decompressed: u64 = 0;
    let mut staging_dir: Option<PathBuf> = None;

    for idx in 0..archive.len() {
        if expected_set.is_empty() {
            break;
        }
        let remaining_decomp = limits
            .max_total_extracted_bytes
            .saturating_sub(total_decompressed);
        let remaining_wire = limits
            .max_total_extracted_bytes
            .saturating_sub(total_extracted);
        let remaining = remaining_decomp.min(remaining_wire);
        if remaining == 0 {
            warnings.push(format!("{label} ZIP 解压总量达到保护上限，其余文件改由并发回退拉取"));
            break;
        }
        let entry = match archive.by_index(idx) {
            Ok(e) => e,
            Err(e) => {
                warnings.push(format!("读取{label} ZIP 条目 #{idx} 失败: {e}"));
                continue;
            }
        };
        if entry.is_dir() {
            continue;
        }
        let Some((name, is_zstd)) =
            crate::http_server::parse_bundle_entry_hash(entry.name(), false)
        else {
            continue;
        };
        // Remove immediately so duplicate entries (including `{hash}` + `{hash}.zst`) cannot amplify extraction.
        if !expected_set.remove(&name) {
            continue;
        }
        let entry_cap = remaining.min(limits.max_entry_bytes);
        let read_limit = entry_cap.saturating_add(1);

        if is_zstd {
            let stg = match staging_dir.as_ref() {
                Some(d) => d.clone(),
                None => {
                    let d = state.cas_snapshot()?.staging_dir();
                    fs::create_dir_all(&d)
                        .map_err(|e| ApiError::internal(format!("创建解压临时目录失败: {e}")))?;
                    staging_dir = Some(d.clone());
                    d
                }
            };
            let part_path = stg.join(format!(".tmp-bundle-dl-{}.zst", Uuid::new_v4()));
            let part_guard = MirrorTempFileGuard(part_path.clone());
            let mut limited = entry.take(read_limit);
            let mut buf = [0u8; 64 * 1024];
            let mut entry_bytes: u64 = 0;
            let mut read_err: Option<String> = None;
            {
                let part_file = File::create(&part_path)
                    .map_err(|e| ApiError::internal(format!("创建{label}临时文件失败: {e}")))?;
                let mut writer = BufWriter::with_capacity(64 * 1024, part_file);
                loop {
                    match limited.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            entry_bytes = entry_bytes.saturating_add(n as u64);
                            total_extracted = total_extracted.saturating_add(n as u64);
                            if entry_bytes > entry_cap
                                || total_extracted > limits.max_total_extracted_bytes
                            {
                                break;
                            }
                            if let Err(e) = writer.write_all(&buf[..n]) {
                                read_err = Some(e.to_string());
                                break;
                            }
                        }
                        Err(e) => {
                            read_err = Some(e.to_string());
                            break;
                        }
                    }
                }
                if let Err(e) = writer.flush() {
                    if read_err.is_none() {
                        read_err = Some(e.to_string());
                    }
                }
            }
            if let Some(e) = read_err {
                warnings.push(format!("解压{label}文件块 {name} 失败: {e}"));
                drop(part_guard);
                continue;
            }
            if entry_bytes > entry_cap {
                if entry_bytes > limits.max_entry_bytes {
                    warnings.push(format!("{label}文件块 {name} 解压体积超出上限，已跳过"));
                } else {
                    warnings.push(format!("{label} ZIP 解压总量达到保护上限，其余文件改由并发回退拉取"));
                }
                drop(part_guard);
                if total_extracted >= limits.max_total_extracted_bytes {
                    break;
                }
                continue;
            }
            let expected_raw_size = expected_sizes.get(&name).copied();
            match state.put_verified_blob_file_with_codec_capped(
                &name,
                &part_path,
                true,
                expected_raw_size,
                Some(entry_cap),
            ) {
                Ok(put_res) => {
                    total_decompressed = total_decompressed.saturating_add(put_res.raw_size);
                    verified.push(name);
                }
                Err(e) => {
                    let charge = expected_raw_size.unwrap_or(entry_cap).min(entry_cap);
                    total_decompressed = total_decompressed.saturating_add(charge);
                    warnings.push(format!(
                        "{label}文件块 {name} Zstd/BLAKE3 校验失败（可能被篡改或损坏）: {}",
                        e.message
                    ));
                    if total_decompressed >= limits.max_total_extracted_bytes {
                        warnings.push(format!(
                            "{label} ZIP 解压总量达到保护上限，其余文件改由并发回退拉取"
                        ));
                        drop(part_guard);
                        break;
                    }
                }
            }
            drop(part_guard);
            continue;
        }

        let mut buf = Vec::new();
        let read_res = entry.take(read_limit).read_to_end(&mut buf);
        total_extracted = total_extracted.saturating_add(buf.len() as u64);
        total_decompressed = total_decompressed.saturating_add(buf.len() as u64);
        if let Err(e) = read_res {
            warnings.push(format!("解压{label}文件块 {name} 失败: {e}"));
            if total_extracted >= limits.max_total_extracted_bytes
                || total_decompressed >= limits.max_total_extracted_bytes
            {
                warnings.push(format!("{label} ZIP 解压总量达到保护上限，其余文件改由并发回退拉取"));
                break;
            }
            continue;
        }
        if buf.len() as u64 > entry_cap {
            if buf.len() as u64 > limits.max_entry_bytes {
                warnings.push(format!("{label}文件块 {name} 解压体积超出上限，已跳过"));
            } else {
                warnings.push(format!("{label} ZIP 解压总量达到保护上限，其余文件改由并发回退拉取"));
            }
            if total_extracted >= limits.max_total_extracted_bytes
                || total_decompressed >= limits.max_total_extracted_bytes
            {
                break;
            }
            continue;
        }
        match state.put_verified_blob(&name, &buf) {
            Ok(_) => verified.push(name),
            Err(e) => warnings.push(format!(
                "{label}文件块 {name} BLAKE3 校验失败（可能被篡改或损坏）: {}",
                e.message
            )),
        }
    }
    Ok((verified, warnings))
}

#[allow(clippy::too_many_arguments)]
async fn pull_reference_blobs_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    local_node: Option<&LocalNodeIdentity>,
    remote_active_versions: &HashMap<String, String>,
    sync_tid: Option<&str>,
    logs: &mut Vec<(String, String)>,
) -> (u64, u64) {
    let st_query = Arc::clone(state);
    let ref_stubs = match run_blocking(move || {
        let engine = st_query.lock_engine()?;
        let ref_variant_ids: HashSet<String> = engine
            .db()
            .list_assets()?
            .into_iter()
            .filter(|a| a.kind == "reference")
            .flat_map(|a| std::iter::once(a.id).chain(a.legacy_variant_id))
            .collect();
        if ref_variant_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stubs = Vec::new();
        for v in engine.db().list_all_versions_raw()? {
            if v.sync_state != CommitSyncState::RemoteStub {
                continue;
            }
            if !ref_variant_ids.contains(&v.variant_id) {
                continue;
            }
            let pending = engine
                .db()
                .list_pending_commit_files(&v.id)
                .unwrap_or_default();
            stubs.push((v.created_at, v.id, v.variant_id, pending));
        }
        stubs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        Ok(stubs)
    })
    .await
    {
        Ok(s) => s,
        Err(e) => {
            logs.push(("warn".to_string(), format!("扫描本地参考图占位提交失败: {}", e.message)));
            return (0, 0);
        }
    };

    if ref_stubs.is_empty() {
        return (0, 0);
    }

    let cas = match state.cas_snapshot() {
        Ok(c) => c,
        Err(e) => {
            logs.push(("warn".to_string(), format!("打开本地 CAS 失败，跳过参考图缓存: {}", e.message)));
            return (0, 0);
        }
    };

    let mut missing_sizes: HashMap<String, u64> = HashMap::new();
    for (_created_at, _cid, _vid, pending) in &ref_stubs {
        for pf in pending {
            if pf.layout != LayoutKind::WholeBlob {
                continue;
            }
            let h = pf.blake3_hash.trim().to_ascii_lowercase();
            if !is_valid_blake3_hex(&h) {
                continue;
            }
            let already_local = cas.locate_existing_blob(&h).ok().flatten().is_some();
            if !already_local {
                missing_sizes
                    .entry(h)
                    .and_modify(|cur| {
                        if pf.raw_size > *cur {
                            *cur = pf.raw_size;
                        }
                    })
                    .or_insert(pf.raw_size);
            }
        }
    }

    let mut cached_blobs: u64 = 0;
    if !missing_sizes.is_empty() {
        let mut bundle_candidates: Vec<(String, u64)> = Vec::new();
        let mut remaining_missing: HashMap<String, u64> = missing_sizes.clone();
        for (h, sz) in &missing_sizes {
            if *sz <= REF_PULL_BUNDLE_MAX_RAW_BYTES {
                bundle_candidates.push((h.clone(), *sz));
            }
        }
        bundle_candidates.sort_by(|a, b| a.0.cmp(&b.0));

        let mut batches: Vec<Vec<String>> = Vec::new();
        let mut cur_batch: Vec<String> = Vec::new();
        let mut cur_bytes: u64 = 0;
        for (h, sz) in bundle_candidates {
            if !cur_batch.is_empty()
                && (cur_batch.len() >= REF_PULL_BUNDLE_MAX_HASHES
                    || cur_bytes.saturating_add(sz) > REF_PULL_BUNDLE_MAX_RAW_BYTES)
            {
                batches.push(std::mem::take(&mut cur_batch));
                cur_bytes = 0;
            }
            cur_bytes = cur_bytes.saturating_add(sz);
            cur_batch.push(h);
        }
        if !cur_batch.is_empty() {
            batches.push(cur_batch);
        }

        // Fast Path: zero-recompress .zst Stored batches via POST /api/blobs/download-bundle
        for batch in batches {
            let expected_set: HashSet<String> = batch.iter().cloned().collect();
            let expected_sizes: HashMap<String, u64> = batch
                .iter()
                .filter_map(|h| remaining_missing.get(h).map(|sz| (h.clone(), *sz)))
                .collect();
            let mut req = apply_mirror_auth(
                client
                    .post(format!("{remote_url}/api/blobs/download-bundle"))
                    .header(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER, "1")
                    .json(&serde_json::json!({ "hashes": batch, "acceptZstdEntries": true })),
                auth,
            );
            if let Some(node) = local_node {
                req = apply_node_identity_headers(req, node);
            }
            let mut resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    logs.push((
                        "warn".to_string(),
                        format!("批量参考图包请求失败，回退至并发单图拉取: {e}"),
                    ));
                    break;
                }
            };
            let code = resp.status().as_u16();
            if matches!(code, 404 | 405 | 501) {
                break;
            }
            let resp_ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let final_url = resp.url().to_string();
            if !resp.status().is_success()
                || resp_ct.to_ascii_lowercase().contains("text/html")
                || is_cf_access_url(&final_url)
            {
                logs.push((
                    "warn".to_string(),
                    format!("批量参考图包返回 HTTP {code}，回退至并发单图拉取"),
                ));
                break;
            }

            let staging_dir = cas.staging_dir();
            if fs::create_dir_all(&staging_dir).is_err() {
                break;
            }
            let tmp_path = staging_dir.join(format!(".tmp-ref-pull-{}.zip", Uuid::new_v4()));
            let tmp_guard = MirrorTempFileGuard(tmp_path.clone());
            let mut zip_writer = match File::create(&tmp_path) {
                Ok(f) => BufWriter::with_capacity(128 * 1024, f),
                Err(_) => break,
            };
            let mut dl_ok = true;
            let mut zip_written: u64 = 0;
            loop {
                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if chunk.is_empty() {
                            continue;
                        }
                        zip_written = zip_written.saturating_add(chunk.len() as u64);
                        if zip_written > REF_PULL_BUNDLE_MAX_ZIP_BYTES {
                            dl_ok = false;
                            logs.push((
                                "warn".to_string(),
                                "批量参考图包超过大小上限，已中断并回退".to_string(),
                            ));
                            break;
                        }
                        record_dl_bytes(state, sync_tid, chunk.len() as u64);
                        if zip_writer.write_all(&chunk).is_err() {
                            dl_ok = false;
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        dl_ok = false;
                        logs.push((
                            "warn".to_string(),
                            format!("批量参考图包下载中断，回退至并发单图拉取: {e}"),
                        ));
                        break;
                    }
                }
            }
            if !dl_ok || zip_writer.flush().is_err() {
                drop(zip_writer);
                drop(tmp_guard);
                break;
            }
            drop(zip_writer);

            let st_extract = Arc::clone(state);
            let extract_path = tmp_path.clone();
            let extract_res = run_blocking(move || {
                extract_verified_bundle_zip_with_limits(
                    &st_extract,
                    &extract_path,
                    expected_set,
                    &expected_sizes,
                    BundleExtractLimits {
                        max_entry_bytes: REF_PULL_BUNDLE_MAX_ENTRY_BYTES,
                        max_total_extracted_bytes: REF_PULL_BUNDLE_MAX_TOTAL_EXTRACTED_BYTES,
                        label: "参考图",
                    },
                )
            })
            .await;
            drop(tmp_guard);

            match extract_res {
                Ok((verified, warnings)) => {
                    for w in warnings {
                        logs.push(("warn".to_string(), w));
                    }
                    for h in verified {
                        if remaining_missing.remove(&h).is_some() {
                            cached_blobs = cached_blobs.saturating_add(1);
                        }
                    }
                }
                Err(e) => {
                    logs.push((
                        "warn".to_string(),
                        format!("解包批量参考图包失败，回退至并发单图拉取: {}", e.message),
                    ));
                    break;
                }
            }
        }

        // Graceful Concurrent Fallback: Semaphore(6) + GET /api/blobs/{hash}
        if !remaining_missing.is_empty() {
            let sem = Arc::new(Semaphore::new(REF_PULL_FALLBACK_CONCURRENCY));
            let mut join_set: JoinSet<Result<String, String>> = JoinSet::new();

            for (hash, _sz) in remaining_missing.drain() {
                let st_one = Arc::clone(state);
                let client_one = client.clone();
                let url_base = remote_url.to_string();
                let auth_one = auth.clone();
                let node_one = local_node.cloned();
                let sem_one = Arc::clone(&sem);
                let tid_one = sync_tid.map(ToOwned::to_owned);

                join_set.spawn(async move {
                    let _permit = sem_one
                        .acquire_owned()
                        .await
                        .map_err(|_| format!("参考图并发拉取信号量关闭 ({hash})"))?;
                    let mut req = apply_mirror_auth(
                        client_one.get(format!("{url_base}/api/blobs/{hash}")),
                        &auth_one,
                    );
                    if let Some(ref node) = node_one {
                        req = apply_node_identity_headers(req, node);
                    }
                    let mut resp = req
                        .send()
                        .await
                        .map_err(|e| format!("拉取参考图 {hash} 失败: {e}"))?;
                    let final_url = resp.url().to_string();
                    if !resp.status().is_success() || is_cf_access_url(&final_url) {
                        return Err(format!(
                            "拉取参考图 {hash} 返回 HTTP {}",
                            resp.status().as_u16()
                        ));
                    }
                    if let Some(len) = resp.content_length() {
                        if len > REF_PULL_FALLBACK_MAX_FILE_BYTES {
                            return Err(format!("参考图 {hash} 超过单图大小上限"));
                        }
                    }

                    let mut bytes: Vec<u8> = Vec::new();
                    loop {
                        match resp.chunk().await {
                            Ok(Some(chunk)) => {
                                if chunk.is_empty() {
                                    continue;
                                }
                                if (bytes.len() as u64).saturating_add(chunk.len() as u64)
                                    > REF_PULL_FALLBACK_MAX_FILE_BYTES
                                {
                                    return Err(format!("参考图 {hash} 超过单图大小上限"));
                                }
                                record_dl_bytes(&st_one, tid_one.as_deref(), chunk.len() as u64);
                                bytes.extend_from_slice(&chunk);
                            }
                            Ok(None) => break,
                            Err(e) => return Err(format!("读取参考图 {hash} 失败: {e}")),
                        }
                    }

                    let st_put = Arc::clone(&st_one);
                    let h_put = hash.clone();
                    run_blocking(move || {
                        let _ = st_put.put_verified_blob(&h_put, &bytes)?;
                        Ok(())
                    })
                    .await
                    .map_err(|e| format!("参考图 {hash} BLAKE3 校验失败: {}", e.message))?;
                    Ok(hash)
                });
            }

            while let Some(joined) = join_set.join_next().await {
                match joined {
                    Ok(Ok(_h)) => cached_blobs = cached_blobs.saturating_add(1),
                    Ok(Err(warn_msg)) => logs.push(("warn".to_string(), warn_msg)),
                    Err(e) => logs.push(("warn".to_string(), format!("参考图拉取任务异常: {e}"))),
                }
            }
        }
    }

    // Promote every reference stub commit whose blobs are now completely present locally.
    let mut hydrated_references: u64 = 0;
    let mut touched_variants: HashSet<String> = HashSet::new();
    for (_created_at, cid, vid, pending) in ref_stubs {
        let all_ready = pending.iter().all(|pf| match pf.layout {
            LayoutKind::WholeBlob => {
                let h = pf.blake3_hash.trim().to_ascii_lowercase();
                is_valid_blake3_hex(&h) && cas.locate_existing_blob(&h).ok().flatten().is_some()
            }
            LayoutKind::Chunked => false,
        });
        if !all_ready {
            continue;
        }
        let commit_lock = state.mirror_runtime.commit_hydrate_lock(&cid);
        let _commit_guard = commit_lock.lock().await;
        let st_promote = Arc::clone(state);
        let cid_p = cid.clone();
        match run_blocking(move || {
            let engine = st_promote.lock_engine()?;
            let _ = engine.promote_remote_stub_commit(&cid_p)?;
            Ok(())
        })
        .await
        {
            Ok(()) => {
                hydrated_references = hydrated_references.saturating_add(1);
                touched_variants.insert(vid);
            }
            Err(e) => logs.push((
                "warn".to_string(),
                format!("提升参考图提交 {cid} 为本地完整状态失败: {}", e.message),
            )),
        }
    }

    // Advance variants.active_version_id and refresh cover slots for every promoted reference variant
    // so multi-version reference sets never stay pinned to v1.0 or stale covers.
    if !touched_variants.is_empty() {
        let st_cov = Arc::clone(state);
        let rem_active_map = remote_active_versions.clone();
        let _ = run_blocking(move || {
            let engine = st_cov.lock_engine()?;
            for vid in touched_variants {
                let Ok(local_var) = engine.db().get_variant(&vid) else {
                    continue;
                };
                let preferred_remote = rem_active_map.get(&vid).cloned().filter(|id| {
                    engine
                        .db()
                        .get_version(id)
                        .map(|v| v.sync_state == CommitSyncState::Complete)
                        .unwrap_or(false)
                });
                let preferred_branch_head = preferred_remote.clone().or_else(|| {
                    engine
                        .db()
                        .resolve_asset_ids(&vid)
                        .ok()
                        .and_then(|(aid, _)| {
                            engine
                                .db()
                                .get_ref(&aid, vault_core::RefKind::Branch, "main")
                                .ok()
                                .flatten()
                        })
                        .map(|r| r.target_version_id)
                        .filter(|id| {
                            engine
                                .db()
                                .get_version(id)
                                .map(|v| v.sync_state == CommitSyncState::Complete)
                                .unwrap_or(false)
                        })
                });
                let target_active = preferred_branch_head.or_else(|| {
                    engine
                        .db()
                        .list_versions(&vid)
                        .ok()
                        .and_then(|mut vers| {
                            vers.retain(|v| v.sync_state == CommitSyncState::Complete);
                            vers.sort_by(|a, b| {
                                b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id))
                            });
                            vers.into_iter().next().map(|v| v.id)
                        })
                });
                if let Some(active_id) = target_active {
                    if local_var.active_version_id.as_deref() != Some(active_id.as_str()) {
                        let _ = engine.db().update_variant_active_version(
                            &vid,
                            Some(&active_id),
                            None,
                            None,
                        );
                    }
                    let active_files = engine.db().list_version_files(&active_id).unwrap_or_default();
                    let _ = crate::v2_references::sync_reference_cover_slots(
                        engine.db(),
                        &vid,
                        &active_files,
                    );
                }
            }
            Ok(())
        })
        .await;
    }

    (hydrated_references, cached_blobs)
}

async fn pull_preview_glbs_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    local_node: Option<&LocalNodeIdentity>,
    preview_glbs: Vec<vault_core::BlobPreviewGlbRecord>,
    sync_tid: Option<&str>,
) {
    let cas = match state.cas_snapshot() {
        Ok(c) => c,
        Err(_) => return,
    };

    // Deduplicate identical GLB blob downloads while preserving all metadata records referencing each hash.
    let mut records_by_hash: HashMap<String, Vec<vault_core::BlobPreviewGlbRecord>> =
        HashMap::new();
    for p in preview_glbs {
        let glb_hash = p.glb_blake3_hash.trim().to_ascii_lowercase();
        if glb_hash.is_empty() || !is_valid_blake3_hex(&glb_hash) {
            continue;
        }
        records_by_hash.entry(glb_hash).or_default().push(p);
    }

    let sem = Arc::new(Semaphore::new(GLB_PREVIEW_PULL_CONCURRENCY));
    let mut join_set = JoinSet::new();

    for (glb_hash, records) in records_by_hash {
        let st_one = Arc::clone(state);
        let cas_one = cas.clone();
        let client_one = client.clone();
        let url_base = remote_url.to_string();
        let auth_one = auth.clone();
        let node_one = local_node.cloned();
        let sem_one = Arc::clone(&sem);
        let tid_one = sync_tid.map(ToOwned::to_owned);

        join_set.spawn(async move {
            let _permit = match sem_one.acquire_owned().await {
                Ok(p) => p,
                Err(_) => return,
            };
            if cas_one.locate_existing_blob(&glb_hash).ok().flatten().is_none() {
                let mut req = apply_mirror_auth(
                    client_one.get(format!("{url_base}/api/blobs/{glb_hash}")),
                    &auth_one,
                );
                if let Some(ref node) = node_one {
                    req = apply_node_identity_headers(req, node);
                }
                let Ok(mut resp) = req.send().await else {
                    return;
                };
                if !resp.status().is_success() || is_cf_access_url(resp.url().as_str()) {
                    return;
                }
                if let Some(len) = resp.content_length() {
                    if len > crate::v2_preview3d::MAX_PREVIEW_GLB_BYTES {
                        return;
                    }
                }
                let mut bytes = Vec::new();
                loop {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            if chunk.is_empty() {
                                continue;
                            }
                            if (bytes.len() as u64).saturating_add(chunk.len() as u64)
                                > crate::v2_preview3d::MAX_PREVIEW_GLB_BYTES
                            {
                                return;
                            }
                            record_dl_bytes(&st_one, tid_one.as_deref(), chunk.len() as u64);
                            bytes.extend_from_slice(&chunk);
                        }
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
                let st_put = Arc::clone(&st_one);
                let h_put = glb_hash.clone();
                if run_blocking(move || {
                    let _ = st_put.put_verified_blob(&h_put, &bytes)?;
                    Ok(())
                })
                .await
                .is_err()
                {
                    return;
                }
            }
            let st_rec = Arc::clone(&st_one);
            let _ = run_blocking(move || {
                for p in records {
                    let _ = st_rec.record_synced_blob_preview_glb(
                        &p.source_blake3_hash,
                        &glb_hash,
                        p.vertex_count,
                        p.face_count,
                        p.file_size,
                        &p.generator,
                    );
                }
                Ok(())
            })
            .await;
        });
    }

    while join_set.join_next().await.is_some() {}
}

pub async fn hydrate_commit_from_remote(
    state: &Arc<AppState>,
    commit_id: &str,
) -> Result<serde_json::Value, ApiError> {
    // Per-commit singleflight lock prevents concurrent auto-hydrate / manual hydrate races
    let commit_lock = state.mirror_runtime.commit_hydrate_lock(commit_id);
    let _commit_guard = commit_lock.lock().await;

    let st_cfg = Arc::clone(state);
    let (effective_remote_url, auth) = run_blocking(move || {
        let settings = st_cfg.get_settings().ok();
        let engine = st_cfg.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let prefs = load_mirror_prefs(&engine);
        let eff_url = resolve_effective_mirror_remote_url(&cfg, settings.as_ref());
        let auth = resolve_mirror_auth_headers(&st_cfg, &cfg, &prefs, settings.as_ref(), &eff_url);
        Ok((eff_url, auth))
    })
    .await?;

    let res = hydrate_single_commit_from_remote_with_auth(
        state,
        &effective_remote_url,
        &auth,
        commit_id,
    )
    .await?;
    serde_json::to_value(res).map_err(|e| ApiError::internal(e.to_string()))
}

async fn handle_hydrate_commit(
    State(state): State<Arc<AppState>>,
    Path(commit_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(hydrate_commit_from_remote(&state, &commit_id).await?))
}

// -----------------------------------------------------------------------------
// Pin-to-Local-Cache Endpoint & Background Hydration
// -----------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinCacheRequest {
    pub action: String, // "pin" | "unpin"
    #[serde(default)]
    pub character_names: Vec<String>,
    #[serde(default)]
    pub asset_ids: Vec<String>,
    #[serde(default)]
    pub commit_ids: Vec<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default = "default_true")]
    pub hydrate_now: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinCacheResponse {
    pub ok: bool,
    pub action: String,
    pub pinned_asset_ids: Vec<String>,
    pub pinned_characters: Vec<String>,
    pub queued: bool,
    pub task_id: Option<String>,
    pub message: String,
}

fn target_matches_unpin(
    target: &serde_json::Value,
    removed_chars_lower: &HashSet<String>,
    removed_assets: &HashSet<String>,
) -> bool {
    let Some(obj) = target.as_object() else {
        return false;
    };
    let kind = obj
        .get("kind")
        .or_else(|| obj.get("type"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    if !removed_chars_lower.is_empty() {
        if let Some(ch) = obj
            .get("characterName")
            .or_else(|| obj.get("character"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if removed_chars_lower.contains(&ch.to_lowercase()) {
                return true;
            }
        }
        if kind == "character" {
            if let Some(val) = obj
                .get("value")
                .or_else(|| obj.get("target"))
                .or_else(|| obj.get("name"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if removed_chars_lower.contains(&val.to_lowercase()) {
                    return true;
                }
            }
        }
    }

    if !removed_assets.is_empty() {
        let asset_id_opt = obj
            .get("assetId")
            .or_else(|| {
                if kind == "asset" {
                    obj.get("value").or_else(|| obj.get("target"))
                } else {
                    None
                }
            })
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(aid) = asset_id_opt {
            if removed_assets.contains(aid) {
                return true;
            }
        }
    }
    false
}

pub async fn pin_and_cache_to_local(
    state: Arc<AppState>,
    req: PinCacheRequest,
) -> Result<PinCacheResponse, ApiError> {
    if state.runtime_mode() == "docker" {
        return Err(ApiError::forbidden(
            "服务端 (Docker) 模式不支持固定到本地缓存。",
        ));
    }

    let action = req.action.trim().to_ascii_lowercase();
    if action != "pin" && action != "unpin" {
        return Err(ApiError::bad_request(format!(
            "不支持的 action '{}'，仅支持 'pin' 或 'unpin'",
            req.action
        )));
    }

    // Deduplicate inputs while preserving display casing
    let mut char_names: Vec<String> = Vec::new();
    let mut char_seen: HashSet<String> = HashSet::new();
    for raw in req.character_names {
        let t = raw.trim();
        if !t.is_empty() && char_seen.insert(t.to_lowercase()) {
            char_names.push(t.to_string());
        }
    }
    let mut asset_ids: Vec<String> = Vec::new();
    let mut asset_seen: HashSet<String> = HashSet::new();
    for raw in req.asset_ids {
        let t = raw.trim();
        if !t.is_empty() && asset_seen.insert(t.to_string()) {
            asset_ids.push(t.to_string());
        }
    }
    let mut commit_ids: Vec<String> = Vec::new();
    let mut commit_seen: HashSet<String> = HashSet::new();
    for raw in req.commit_ids {
        let t = raw.trim();
        if !t.is_empty() && commit_seen.insert(t.to_string()) {
            commit_ids.push(t.to_string());
        }
    }

    let st_save = Arc::clone(&state);
    let action_save = action.clone();
    let chars_save = char_names.clone();
    let assets_save = asset_ids.clone();
    let (pinned_asset_ids, pinned_characters, effective_remote_url, auth) =
        run_blocking(move || {
            let settings = st_save.get_settings().ok();
            let engine = st_save.lock_engine()?;
            let mut cfg = engine.get_edge_mirror_config()?;
            let mut prefs = load_mirror_prefs(&engine);

            if action_save == "pin" {
                let mut existing_chars: HashSet<String> = prefs
                    .pinned_characters
                    .iter()
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
                for ch in &chars_save {
                    let key = ch.to_lowercase();
                    if existing_chars.insert(key) {
                        prefs.pinned_characters.push(ch.clone());
                    }
                }
                let mut existing_assets: HashSet<String> = cfg
                    .pinned_asset_ids
                    .iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                for aid in &assets_save {
                    if existing_assets.insert(aid.clone()) {
                        cfg.pinned_asset_ids.push(aid.clone());
                    }
                    let already_in_targets = prefs.pinned_targets.iter().any(|t| {
                        let Some(obj) = t.as_object() else {
                            return false;
                        };
                        let t_aid = obj
                            .get("assetId")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .unwrap_or("");
                        let t_br = obj
                            .get("branchName")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .unwrap_or("");
                        t_aid == aid.as_str() && t_br.is_empty()
                    });
                    if !already_in_targets {
                        prefs.pinned_targets.push(serde_json::json!({
                            "assetId": aid,
                        }));
                    }
                }
            } else {
                let rm_chars: HashSet<String> =
                    chars_save.iter().map(|s| s.to_lowercase()).collect();
                let mut rm_assets: HashSet<String> = assets_save.iter().cloned().collect();
                for id in &assets_save {
                    if let Ok((aid, vid_opt)) = engine.db().resolve_asset_ids(id) {
                        rm_assets.insert(aid);
                        if let Some(vid) = vid_opt {
                            rm_assets.insert(vid);
                        }
                    }
                }
                prefs
                    .pinned_characters
                    .retain(|c| !rm_chars.contains(&c.trim().to_lowercase()));
                cfg.pinned_asset_ids
                    .retain(|a| !rm_assets.contains(a.trim()));
                prefs
                    .pinned_targets
                    .retain(|t| !target_matches_unpin(t, &rm_chars, &rm_assets));
            }

            let saved_cfg = engine.save_edge_mirror_config(&cfg)?;
            save_mirror_prefs(&engine, &prefs);
            let eff_url = resolve_effective_mirror_remote_url(&saved_cfg, settings.as_ref());
            let auth =
                resolve_mirror_auth_headers(&st_save, &saved_cfg, &prefs, settings.as_ref(), &eff_url);
            Ok((
                saved_cfg.pinned_asset_ids,
                prefs.pinned_characters,
                eff_url,
                auth,
            ))
        })
        .await?;

    if action == "unpin" {
        return Ok(PinCacheResponse {
            ok: true,
            action,
            pinned_asset_ids,
            pinned_characters,
            queued: false,
            task_id: None,
            message: "已从固定缓存清单移除".to_string(),
        });
    }

    if !req.hydrate_now {
        return Ok(PinCacheResponse {
            ok: true,
            action,
            pinned_asset_ids,
            pinned_characters,
            queued: false,
            task_id: None,
            message: "已加入固定清单".to_string(),
        });
    }

    if effective_remote_url.is_empty() {
        return Ok(PinCacheResponse {
            ok: true,
            action,
            pinned_asset_ids,
            pinned_characters,
            queued: false,
            task_id: None,
            message: "已加入固定清单（未配置远端 NAS 地址，暂不拉取）".to_string(),
        });
    }

    let label_summary = req
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if !char_names.is_empty() {
                char_names.join("、")
            } else if !asset_ids.is_empty() {
                format!("{} 个模型", asset_ids.len())
            } else if !commit_ids.is_empty() {
                format!("{} 个提交", commit_ids.len())
            } else {
                "固定清单".to_string()
            }
        });

    let tid = format!("pin-cache-{}", Uuid::new_v4());
    let title = format!("缓存到本地：{label_summary}");
    state.transfers.start_task(
        &tid,
        "mirror_hydrate",
        title,
        "download",
        None,
        None,
        None,
        false,
    );
    state.transfers.update_task(
        &tid,
        Some("syncing"),
        Some("正在同步远端目录清单..."),
        Some(-1.0),
        None,
        None,
        None,
        None,
    );

    let bg_state = Arc::clone(&state);
    let bg_tid = tid.clone();
    let bg_url = effective_remote_url.clone();
    let bg_auth = auth.clone();
    let bg_chars = char_names;
    let bg_assets = asset_ids;
    let bg_commits = commit_ids;

    tokio::spawn(async move {
        struct PinCacheTaskGuard {
            transfers: Arc<crate::transfer_telemetry::TransferTelemetryHub>,
            id: String,
            active: bool,
        }
        impl Drop for PinCacheTaskGuard {
            fn drop(&mut self) {
                if self.active {
                    self.transfers
                        .finish_task(&self.id, "failed", "后台缓存任务意外中断");
                }
            }
        }
        let mut guard = PinCacheTaskGuard {
            transfers: Arc::clone(&bg_state.transfers),
            id: bg_tid.clone(),
            active: true,
        };

        // 1. Pull remote catalog delta first so any un-synced models/commits become local RemoteStubs
        let delta_err = match build_mirror_http_client() {
            Ok(client) => {
                match pull_and_apply_remote_catalog_delta(
                    &bg_state,
                    &client,
                    &bg_url,
                    &bg_auth,
                    None,
                    None,
                    false,
                    false,
                    false,
                    false,
                )
                .await
                {
                    Ok(_) => None,
                    Err(e) => Some(e.message),
                }
            }
            Err(e) => Some(e.message),
        };

        // 2. Resolve matching RemoteStub commits
        let st_res = Arc::clone(&bg_state);
        let chars_res = bg_chars;
        let assets_res = bg_assets;
        let commits_res = bg_commits;
        let stub_ids = match run_blocking(move || {
            let engine = st_res.lock_engine()?;
            let mut target_assets: HashSet<String> = HashSet::new();
            for aid in &assets_res {
                target_assets.insert(aid.clone());
                if let Ok((resolved_aid, vid_opt)) = engine.db().resolve_asset_ids(aid) {
                    target_assets.insert(resolved_aid);
                    if let Some(vid) = vid_opt {
                        target_assets.insert(vid);
                    }
                }
            }
            if !chars_res.is_empty() {
                let char_set: HashSet<String> =
                    chars_res.iter().map(|s| s.to_lowercase()).collect();
                if let Ok(tree) = engine.get_library_tree() {
                    for ch in tree.characters {
                        if char_set.contains(&ch.name.trim().to_lowercase()) {
                            for sk in ch.skins {
                                for var in sk.variants {
                                    target_assets.insert(var.id.clone());
                                    if let Ok((aid, _)) = engine.db().resolve_asset_ids(&var.id) {
                                        target_assets.insert(aid);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let explicit_commits: HashSet<String> = commits_res.into_iter().collect();
            let versions = engine.db().list_all_versions_raw()?;
            let mut ids = Vec::new();
            let mut seen = HashSet::new();
            for v in versions {
                if v.sync_state != CommitSyncState::RemoteStub {
                    continue;
                }
                let (aid, _) = engine
                    .db()
                    .resolve_asset_ids(&v.variant_id)
                    .unwrap_or_else(|_| (v.variant_id.clone(), None));
                let matched = explicit_commits.contains(&v.id)
                    || target_assets.contains(&aid)
                    || target_assets.contains(&v.variant_id);
                if matched && seen.insert(v.id.clone()) {
                    ids.push(v.id);
                }
            }
            Ok(ids)
        })
        .await
        {
            Ok(ids) => ids,
            Err(e) => {
                bg_state
                    .transfers
                    .finish_task(&bg_tid, "failed", format!("解析待缓存提交失败: {}", e.message));
                guard.active = false;
                return;
            }
        };

        let total = stub_ids.len() as u64;
        if total == 0 {
            if let Some(err_msg) = delta_err {
                bg_state.transfers.finish_task(
                    &bg_tid,
                    "failed",
                    format!("拉取远端目录失败: {err_msg}"),
                );
            } else {
                bg_state.transfers.finish_task(
                    &bg_tid,
                    "succeeded",
                    "当前无待拉取的远端提交，已全部在本地",
                );
            }
            guard.active = false;
            return;
        }

        bg_state.transfers.update_task(
            &bg_tid,
            Some("downloading"),
            Some(&format!("准备拉取 {total} 个提交...")),
            Some(0.0),
            None,
            None,
            Some(0),
            Some(Some(total)),
        );

        let mut hydrated_ok: u64 = 0;
        let mut failed_cnt: u64 = 0;
        let mut last_err = String::new();
        for (idx, cid) in stub_ids.into_iter().enumerate() {
            let commit_lock = bg_state.mirror_runtime.commit_hydrate_lock(&cid);
            let _commit_guard = commit_lock.lock().await;
            let short_cid = &cid[..cid.len().min(8)];
            bg_state.transfers.update_task(
                &bg_tid,
                Some("downloading"),
                Some(&format!("正在拉取提交 {}/{total} ({short_cid})", idx + 1)),
                Some(idx as f64 / total as f64),
                None,
                None,
                Some(idx as u64),
                Some(Some(total)),
            );
            match hydrate_single_commit_from_remote_with_auth_opt(
                &bg_state,
                &bg_url,
                &bg_auth,
                &cid,
                Some(&bg_tid),
            )
            .await
            {
                Ok(_) => hydrated_ok += 1,
                Err(e) => {
                    failed_cnt += 1;
                    last_err = e.message;
                }
            }
            let done = (idx + 1) as u64;
            bg_state.transfers.update_task(
                &bg_tid,
                Some("downloading"),
                Some(&format!("已处理 {done}/{total} 个提交")),
                Some(done as f64 / total as f64),
                None,
                None,
                Some(done),
                Some(Some(total)),
            );
        }

        if failed_cnt == 0 {
            bg_state.transfers.finish_task(
                &bg_tid,
                "succeeded",
                format!("已缓存 {hydrated_ok} 个提交到本地"),
            );
        } else {
            bg_state.transfers.finish_task(
                &bg_tid,
                "failed",
                format!("已缓存 {hydrated_ok}/{total} 个提交（{failed_cnt} 个失败: {last_err}）"),
            );
        }
        guard.active = false;
    });

    Ok(PinCacheResponse {
        ok: true,
        action,
        pinned_asset_ids,
        pinned_characters,
        queued: true,
        task_id: Some(tid),
        message: format!("已加入固定清单并开始后台缓存：{label_summary}"),
    })
}

async fn handle_pin_cache(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PinCacheRequest>,
) -> Result<Json<PinCacheResponse>, ApiError> {
    Ok(Json(pin_and_cache_to_local(state, req).await?))
}

pub async fn evict_mirror_cache_json(
    state: &Arc<AppState>,
    req: MirrorEvictRequest,
) -> Result<serde_json::Value, ApiError> {
    let res = evict_mirror_cache_inner(state, req).await?;
    serde_json::to_value(res).map_err(|e| ApiError::internal(e.to_string()))
}

async fn handle_evict_cache(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MirrorEvictRequest>,
) -> Result<Json<MirrorEvictResponse>, ApiError> {
    Ok(Json(evict_mirror_cache_inner(&state, req).await?))
}

async fn evict_mirror_cache_inner(
    state: &Arc<AppState>,
    req: MirrorEvictRequest,
) -> Result<MirrorEvictResponse, ApiError> {
    let state = Arc::clone(state);
    run_blocking(move || {
        let _io_write = if !req.dry_run {
            Some(state.acquire_storage_write()?)
        } else {
            None
        };
        let engine = state.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let prefs = load_mirror_prefs(&engine);
        let target_bytes = req.target_bytes.unwrap_or(cfg.max_cache_bytes);

        let stats = vault_core::compute_storage_stats_db_part(engine.db()).ok();
        let initial_bytes = stats
            .as_ref()
            .map(|s| s.compressed_payload_bytes)
            .unwrap_or(0);

        if initial_bytes <= target_bytes {
            return Ok(MirrorEvictResponse {
                dry_run: req.dry_run,
                evicted_blobs: 0,
                evicted_chunks: 0,
                demoted_commits: 0,
                freed_bytes: 0,
                remaining_cache_bytes: initial_bytes,
            });
        }

        // Resolve cfg.pinned_* PLUS prefs.pinned_characters & prefs.pinned_targets BEFORE listing evictable blobs!
        let (effective_pinned_assets, effective_pinned_branches) =
            resolve_effective_pinned_targets(&engine, &cfg, &prefs);
        let pinned_asset_set: HashSet<String> = effective_pinned_assets.iter().cloned().collect();
        let pinned_branch_set: HashSet<String> = effective_pinned_branches.iter().cloned().collect();

        let candidates = engine.list_evictable_blobs_lru_with_options(
            &cfg.node_id,
            &effective_pinned_assets,
            &effective_pinned_branches,
            cfg.sync_references,
        )?;

        // Map blake3_hash -> complete commits referencing it (without raw SQL)
        let all_versions = engine.db().list_all_versions_raw()?;
        let mut commits_by_blob: HashMap<String, Vec<vault_core::Version>> = HashMap::new();
        for v in all_versions {
            if v.sync_state != CommitSyncState::Complete {
                continue;
            }
            if let Ok(files) = engine.db().list_version_files(&v.id) {
                let mut seen_h = HashSet::new();
                for f in files {
                    let h = f.blake3_hash.to_ascii_lowercase();
                    if seen_h.insert(h.clone()) {
                        commits_by_blob.entry(h).or_default().push(v.clone());
                    }
                }
            }
        }

        let protected_skill_blobs = engine
            .db()
            .list_all_skill_protected_blob_hashes()
            .unwrap_or_default();
        let protected_tool_blobs = engine
            .db()
            .list_tool_bundle_referenced_hashes()
            .unwrap_or_default();
        let protected_project_blobs = engine
            .db()
            .list_project_referenced_hashes()
            .unwrap_or_default();
        let (_, protected_pending_blobs, protected_pending_chunks) = engine
            .db()
            .list_pending_commit_protected_hashes()
            .unwrap_or_default();

        let mut remaining_bytes = initial_bytes;
        let mut freed_bytes: u64 = 0;
        let mut evicted_blobs: u64 = 0;
        let mut evicted_chunks: u64 = 0;
        let mut demoted_commit_ids: HashSet<String> = HashSet::new();

        for entry in candidates {
            if remaining_bytes <= target_bytes {
                break;
            }
            let hash = entry.blake3_hash.to_ascii_lowercase();
            if protected_skill_blobs.contains(&hash)
                || protected_tool_blobs.contains(&hash)
                || protected_project_blobs.contains(&hash)
                || protected_pending_blobs.contains(&hash)
            {
                continue;
            }
            let refs = commits_by_blob.get(&hash).cloned().unwrap_or_default();

            // Double safety guard: never evict if referenced by any local-origin or pinned commit
            let blocked_by_ref = refs.iter().any(|v| {
                if v.origin_node_id.is_empty() || v.origin_node_id == cfg.node_id {
                    return true;
                }
                let (aid, _) = engine
                    .db()
                    .resolve_asset_ids(&v.variant_id)
                    .unwrap_or_else(|_| (v.variant_id.clone(), None));
                let br_key = format!("{aid}:{}", v.branch_name);
                pinned_asset_set.contains(&aid)
                    || pinned_asset_set.contains(&v.variant_id)
                    || pinned_branch_set.contains(&br_key)
            });
            if blocked_by_ref {
                continue;
            }

            if req.dry_run {
                for v in &refs {
                    demoted_commit_ids.insert(v.id.clone());
                }
                let est = entry.stored_size.max(entry.raw_size);
                evicted_blobs += 1;
                freed_bytes += est;
                remaining_bytes = remaining_bytes.saturating_sub(est);
                continue;
            }

            // Demote referencing remote commits cleanly back to remote_stub first (NEVER swallow errors!)
            for v in &refs {
                if demoted_commit_ids.insert(v.id.clone()) {
                    engine.demote_commit_to_remote_stub(
                        &v.id,
                        &v.origin_node_id,
                        &v.origin_node_name,
                    )?;
                }
            }

            // Recompute ref_count and verify zero remaining DB references BEFORE unlinking CAS files!
            let _ = engine.db().recompute_blob_ref_counts()?;
            let chunk_refs = engine.db().list_file_chunks(&hash).unwrap_or_default();
            let deleted_db_row = engine.db().delete_blob_record_if_unreferenced(&hash)?;
            if !deleted_db_row {
                // Still referenced by another commit / skill / pending upload — NEVER touch CAS on disk!
                continue;
            }
            let _ = engine.db().delete_blob_lru(&hash);

            let mut removed_b = engine.cas().remove_blob_files(&hash).unwrap_or(0);
            if !chunk_refs.is_empty() {
                let _ = engine.db().delete_file_layout_and_chunks(&hash);
                let _ = engine.db().recompute_chunk_ref_counts();
                for c in chunk_refs {
                    let ch = c.chunk_hash.to_ascii_lowercase();
                    if protected_skill_blobs.contains(&ch)
                        || protected_tool_blobs.contains(&ch)
                        || protected_pending_chunks.contains(&ch)
                    {
                        continue;
                    }
                    let still_used = engine
                        .db()
                        .get_chunk(&ch)
                        .ok()
                        .flatten()
                        .map(|cr| cr.ref_count > 0)
                        .unwrap_or(false);
                    if !still_used {
                        let _ = engine.db().delete_chunk_record(&ch);
                        // Verify chunk row is truly gone from DB before removing disk file
                        if engine.db().get_chunk(&ch).ok().flatten().is_none() {
                            if let Ok(sz) = engine.cas().remove_chunk_file(&ch) {
                                freed_bytes += sz;
                                remaining_bytes = remaining_bytes.saturating_sub(sz);
                                evicted_chunks += 1;
                            }
                        }
                    }
                }
            } else if removed_b == 0 {
                removed_b = entry.stored_size;
            }

            evicted_blobs += 1;
            freed_bytes += removed_b;
            remaining_bytes = remaining_bytes.saturating_sub(removed_b);
        }

        if !req.dry_run {
            let _ = engine.db().recompute_blob_ref_counts();
            let _ = engine.db().recompute_chunk_ref_counts();
        }

        Ok(MirrorEvictResponse {
            dry_run: req.dry_run,
            evicted_blobs,
            evicted_chunks,
            demoted_commits: demoted_commit_ids.len() as u64,
            freed_bytes,
            remaining_cache_bytes: remaining_bytes,
        })
    })
    .await
}

// -----------------------------------------------------------------------------
// Local Skill Materialization (Desktop AI Tool Directories)
// -----------------------------------------------------------------------------

pub(crate) fn resolve_skill_target_dirs(
    workspace_root: &str,
    raw_targets: &[serde_json::Value],
) -> Vec<PathBuf> {
    let ws = workspace_root.trim();
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for entry in raw_targets {
        let (target_id, enabled, custom_path) = if let Some(s) = entry.as_str() {
            (Some(s.trim().to_ascii_lowercase()), true, None)
        } else if let Some(obj) = entry.as_object() {
            let enabled = obj.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
            let tid = obj
                .get("id")
                .or_else(|| obj.get("tool"))
                .or_else(|| obj.get("target"))
                .or_else(|| obj.get("name"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_ascii_lowercase());
            let cpath = obj
                .get("path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            (tid, enabled, cpath)
        } else {
            continue;
        };

        if !enabled {
            continue;
        }

        let resolved: Option<PathBuf> = if let Some(cp) = custom_path {
            let p = PathBuf::from(&cp);
            if p.components().any(|c| matches!(c, Component::ParentDir)) {
                None
            } else if p.is_absolute() {
                Some(p)
            } else if !ws.is_empty() {
                Some(FsPath::new(ws).join(p))
            } else {
                None
            }
        } else if !ws.is_empty() {
            match target_id.as_deref() {
                Some("antigravity" | "agents" | ".agents") => {
                    Some(FsPath::new(ws).join(".agents").join("skills"))
                }
                Some("claude" | "claude-code" | ".claude") => {
                    Some(FsPath::new(ws).join(".claude").join("skills"))
                }
                Some("codex" | ".codex") => Some(FsPath::new(ws).join(".codex").join("skills")),
                Some("cursor" | ".cursor") => Some(FsPath::new(ws).join(".cursor").join("skills")),
                _ => None,
            }
        } else {
            None
        };

        if let Some(dir) = resolved {
            let key = dir.to_string_lossy().to_string();
            let dedup_key = if cfg!(windows) {
                key.to_ascii_lowercase()
            } else {
                key.clone()
            };
            if seen.insert(dedup_key) {
                out.push(dir);
            }
        }
    }
    out
}

fn is_symlink_or_reparse(path: &FsPath) -> std::io::Result<bool> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn ensure_safe_dir_no_symlink(dir: &FsPath) -> Result<(), String> {
    let mut cur = PathBuf::new();
    for comp in dir.components() {
        cur.push(comp);
        // Only check normal directory entries & existing ancestors (skip bare root/prefix checks)
        let is_normal = matches!(comp, Component::Normal(_));
        if !is_normal {
            continue;
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("拒绝写入符号链接/联接目录: '{}'", cur.display()));
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
                    if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                        return Err(format!("拒绝写入符号链接/联接目录: '{}'", cur.display()));
                    }
                }
                if !meta.is_dir() {
                    return Err(format!("目标路径不是目录: '{}'", cur.display()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&cur)
                    .map_err(|ce| format!("创建目录失败 '{}': {ce}", cur.display()))?;
                if is_symlink_or_reparse(&cur).unwrap_or(false) {
                    return Err(format!("拒绝写入符号链接/联接目录: '{}'", cur.display()));
                }
            }
            Err(e) => {
                return Err(format!("检查目录失败 '{}': {e}", cur.display()));
            }
        }
    }
    Ok(())
}

fn prune_stale_skill_files(
    dir: &FsPath,
    skill_root: &FsPath,
    expected_rel: &HashSet<String>,
    removed_files: &mut u64,
    logs: &mut Vec<(String, String)>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                continue;
            }
        }
        if meta.is_dir() {
            prune_stale_skill_files(&path, skill_root, expected_rel, removed_files, logs);
            // Remove empty stale subdirectories (never remove the skill_root itself)
            if path != skill_root {
                if std::fs::read_dir(&path)
                    .map(|mut it| it.next().is_none())
                    .unwrap_or(false)
                {
                    let _ = std::fs::remove_dir(&path);
                }
            }
        } else if meta.is_file() {
            // Never prune transient atomic temp files belonging to concurrent writes
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(".mv-skill-tmp-"))
                .unwrap_or(false)
            {
                continue;
            }
            let Ok(rel) = path.strip_prefix(skill_root) else {
                continue;
            };
            let rel_norm = rel
                .components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            let key = if cfg!(windows) {
                rel_norm.to_ascii_lowercase()
            } else {
                rel_norm
            };
            if !expected_rel.contains(&key) {
                match std::fs::remove_file(&path) {
                    Ok(()) => *removed_files += 1,
                    Err(e) => logs.push((
                        "warn".to_string(),
                        format!("清理过期技能文件失败 '{}': {e}", path.display()),
                    )),
                }
            }
        }
    }
}

fn sanitize_skill_rel_components(rel_path: &str) -> Result<Vec<String>, String> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.starts_with('\\') || trimmed.contains(':') {
        return Err(format!("非法技能文件相对路径: '{rel_path}'"));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(format!("技能文件路径包含非法片段: '{rel_path}'"));
        }
        parts.push(seg.to_string());
    }
    if parts.is_empty() {
        return Err(format!("空技能文件相对路径: '{rel_path}'"));
    }
    Ok(parts)
}

fn write_skill_file_atomic(dest: &FsPath, bytes: &[u8], expected_hash: &str) -> Result<bool, String> {
    if let Ok(meta) = std::fs::symlink_metadata(dest) {
        if meta.file_type().is_symlink() {
            return Err(format!("拒绝覆盖符号链接文件: '{}'", dest.display()));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return Err(format!("拒绝覆盖重解析点文件: '{}'", dest.display()));
            }
        }
        if meta.is_file() && meta.len() == bytes.len() as u64 {
            if let Ok((disk_hash, _)) = CasStore::hash_file(dest) {
                if disk_hash.eq_ignore_ascii_case(expected_hash) {
                    return Ok(false); // unchanged
                }
            }
        }
    }

    let parent = dest
        .parent()
        .ok_or_else(|| format!("无效目标路径: '{}'", dest.display()))?;
    let tmp_path = parent.join(format!(".mv-skill-tmp-{}", Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("写入临时文件失败 '{}': {e}", tmp_path.display()));
    }
    if let Err(e) = std::fs::rename(&tmp_path, dest) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("原子替换文件失败 '{}': {e}", dest.display()));
    }
    Ok(true)
}

pub(crate) fn materialize_skills_to_dirs(
    engine: &vault_core::VaultEngine,
    target_dirs: &[PathBuf],
) -> (u64, Vec<String>, Vec<(String, String)>) {
    let mut logs: Vec<(String, String)> = Vec::new();
    let skills = match engine.get_skills_manifest(None) {
        Ok(m) => m.skills,
        Err(e) => {
            logs.push(("warn".to_string(), format!("读取本地技能清单失败: {e}")));
            return (0, Vec::new(), logs);
        }
    };
    if skills.is_empty() || target_dirs.is_empty() {
        return (0, Vec::new(), logs);
    }

    let mut valid_targets: Vec<PathBuf> = Vec::new();
    for td in target_dirs {
        if let Err(err) = ensure_safe_dir_no_symlink(td) {
            logs.push(("warn".to_string(), err));
            continue;
        }
        valid_targets.push(td.clone());
    }
    if valid_targets.is_empty() {
        return (0, Vec::new(), logs);
    }

    let mut materialized_skill_count: u64 = 0;
    let mut written_files: u64 = 0;
    let mut skipped_files: u64 = 0;
    let mut pruned_files: u64 = 0;

    for skill in &skills {
        if !is_valid_skill_slug(&skill.slug)
            || skill.slug.contains(['/', '\\'])
            || skill.slug == "."
            || skill.slug == ".."
        {
            logs.push((
                "warn".to_string(),
                format!("跳过非法技能标识 slug='{}'", skill.slug),
            ));
            continue;
        }

        // Read this skill's files once and write across all enabled targets
        let mut loaded_files: Vec<(Vec<String>, Vec<u8>, String)> = Vec::with_capacity(skill.files.len());
        for f in &skill.files {
            let parts = match sanitize_skill_rel_components(&f.rel_path) {
                Ok(p) => p,
                Err(e) => {
                    logs.push(("warn".to_string(), format!("技能 {} {}", skill.slug, e)));
                    continue;
                }
            };
            let bytes = match engine.read_skill_file_bytes(&skill.slug, &f.rel_path) {
                Ok((_, b)) => b,
                Err(e) => {
                    logs.push((
                        "warn".to_string(),
                        format!("读取技能 {} 文件 {} 失败: {e}", skill.slug, f.rel_path),
                    ));
                    continue;
                }
            };
            let hash = if f.blake3_hash.trim().is_empty() {
                CasStore::hash_bytes(&bytes)
            } else {
                f.blake3_hash.trim().to_ascii_lowercase()
            };
            loaded_files.push((parts, bytes, hash));
        }

        if loaded_files.is_empty() {
            continue;
        }

        let mut skill_ok = false;
        let expected_rel: HashSet<String> = loaded_files
            .iter()
            .map(|(parts, _, _)| {
                let joined = parts.join("/");
                if cfg!(windows) {
                    joined.to_ascii_lowercase()
                } else {
                    joined
                }
            })
            .collect();
        for td in &valid_targets {
            let skill_dir = td.join(&skill.slug);
            if let Err(err) = ensure_safe_dir_no_symlink(&skill_dir) {
                logs.push(("warn".to_string(), err));
                continue;
            }
            for (parts, bytes, hash) in &loaded_files {
                let mut cur = skill_dir.clone();
                let mut dir_ok = true;
                for dir_seg in &parts[..parts.len() - 1] {
                    cur.push(dir_seg);
                    if let Err(err) = ensure_safe_dir_no_symlink(&cur) {
                        logs.push(("warn".to_string(), err));
                        dir_ok = false;
                        break;
                    }
                }
                if !dir_ok {
                    continue;
                }
                let dest = cur.join(&parts[parts.len() - 1]);
                match write_skill_file_atomic(&dest, bytes, hash) {
                    Ok(true) => {
                        written_files += 1;
                        skill_ok = true;
                    }
                    Ok(false) => {
                        skipped_files += 1;
                        skill_ok = true;
                    }
                    Err(err) => {
                        logs.push(("warn".to_string(), err));
                    }
                }
            }
            prune_stale_skill_files(&skill_dir, &skill_dir, &expected_rel, &mut pruned_files, &mut logs);
        }
        if skill_ok {
            materialized_skill_count += 1;
        }
    }

    let mat_dirs: Vec<String> = valid_targets
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    logs.push((
        "info".to_string(),
        format!(
            "技能落盘完成: {materialized_skill_count} 个技能 -> {} 个目录 (写入 {written_files} 文件，跳过未变更 {skipped_files} 文件，清理过期 {pruned_files} 文件)",
            mat_dirs.len()
        ),
    ));
    (materialized_skill_count, mat_dirs, logs)
}

// -----------------------------------------------------------------------------
// Background Tokio Scheduler
// -----------------------------------------------------------------------------

pub fn spawn_edge_mirror_scheduler(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(30));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if state.mirror_runtime.is_running() {
                continue;
            }
            let st_chk = Arc::clone(&state);
            let should_run = run_blocking(move || {
                let engine = st_chk.lock_engine()?;
                let cfg = engine.get_edge_mirror_config()?;
                if !cfg.enabled || cfg.sync_interval_mins == 0 || cfg.remote_url.trim().is_empty() {
                    return Ok(None);
                }
                let prefs = load_mirror_prefs(&engine);
                if prefs
                    .sync_mode
                    .as_deref()
                    .map(|m| m.eq_ignore_ascii_case("manual"))
                    .unwrap_or(false)
                {
                    return Ok(None);
                }
                let ms = engine.get_edge_mirror_state()?;
                let interval = chrono::Duration::minutes(cfg.sync_interval_mins as i64);
                let elapsed_ok = match ms.last_sync_at.as_deref() {
                    None => true,
                    Some(s) => match chrono::DateTime::parse_from_rfc3339(s) {
                        Ok(dt) => Utc::now().signed_duration_since(dt.with_timezone(&Utc)) >= interval,
                        Err(_) => true,
                    },
                };
                if elapsed_ok {
                    Ok(Some(cfg.sync_skills))
                } else {
                    Ok(None)
                }
            })
            .await;

            if let Ok(Some(include_skills)) = should_run {
                if let Ok(mut guard) = state.mirror_runtime.last_check.lock() {
                    *guard = Some(Instant::now());
                }
                if let Err(err) = trigger_mirror_sync_json(
                    &state,
                    Some("both".to_string()),
                    Some(include_skills),
                    Some(true),
                )
                .await
                {
                    tracing::warn!("Scheduled edge mirror sync failed: {}", err.message);
                }
            }
        }
    });
}

// -----------------------------------------------------------------------------
// Tiny Stdlib-Only Helpers (no extra Cargo deps!)
// -----------------------------------------------------------------------------

fn urlencoded(input: &str) -> String {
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

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::Request;
    use std::sync::atomic::AtomicUsize;
    use tempfile::TempDir;
    use tower::ServiceExt;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn make_test_state(tmp: &TempDir, name: &str, mode: &str) -> Arc<AppState> {
        let vault_root = tmp.path().join(format!("{name}-vault"));
        let workspace = tmp.path().join(format!("{name}-ws"));
        fs::create_dir_all(&workspace).unwrap();
        Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                mode,
                false,
                false,
                None,
            )
            .unwrap(),
        )
    }

    async fn spawn_axum_server(router: Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        (format!("http://{addr}"), handle)
    }

    fn seed_test_skills(server_state: &Arc<AppState>) -> (Vec<vault_core::SkillManifestEntry>, String, String, Vec<u8>) {
        let md_a = "---\nname: Alpha Skill\ndescription: alpha\n---\n# Alpha\n".to_string()
            + &"alpha line content for compression\n".repeat(20);
        let shared_ref = "# Shared reference markdown\nUsed by both alpha and beta.\n".to_string();
        let md_b = "---\nname: Beta Skill\ndescription: beta\n---\n# Beta\n".to_string()
            + &"beta line content for compression\n".repeat(20);
        let png_bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 7, 8, 9, 10, 0, 255];

        let engine = server_state.lock_engine().unwrap();
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "alpha-skill".into(),
                scope: Some("global".into()),
                name: None,
                description: None,
                changelog: Some("v1".into()),
                expected_revision_no: None,
                expected_content_hash: None,
                force: true,
                source_node: Some("nas".into()),
                files: vec![
                    SkillFileInput {
                        rel_path: "SKILL.md".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: Some(md_a),
                        content_bytes: None,
                        mime_type: Some("text/markdown".into()),
                        is_text: Some(true),
                        is_executable: false,
                    },
                    SkillFileInput {
                        rel_path: "references/shared.md".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: Some(shared_ref.clone()),
                        content_bytes: None,
                        mime_type: Some("text/markdown".into()),
                        is_text: Some(true),
                        is_executable: false,
                    },
                    SkillFileInput {
                        rel_path: "assets/icon.png".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: None,
                        content_bytes: Some(png_bytes.clone()),
                        mime_type: Some("image/png".into()),
                        is_text: Some(false),
                        is_executable: false,
                    },
                ],
            })
            .unwrap();
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "beta-skill".into(),
                scope: Some("global".into()),
                name: None,
                description: None,
                changelog: Some("v1".into()),
                expected_revision_no: None,
                expected_content_hash: None,
                force: true,
                source_node: Some("nas".into()),
                files: vec![
                    SkillFileInput {
                        rel_path: "SKILL.md".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: Some(md_b),
                        content_bytes: None,
                        mime_type: Some("text/markdown".into()),
                        is_text: Some(true),
                        is_executable: false,
                    },
                    SkillFileInput {
                        rel_path: "references/shared.md".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: Some(shared_ref.clone()),
                        content_bytes: None,
                        mime_type: Some("text/markdown".into()),
                        is_text: Some(true),
                        is_executable: false,
                    },
                ],
            })
            .unwrap();

        let manifest = engine.get_skills_manifest(None).unwrap().skills;
        let shared_hash = CasStore::hash_bytes(shared_ref.as_bytes());
        (manifest, shared_ref, shared_hash, png_bytes)
    }

    #[tokio::test]
    async fn pull_skills_fast_bundle_dedup_and_transfer_telemetry() {
        let tmp = TempDir::new().unwrap();
        let server_state = make_test_state(&tmp, "srv", "server");
        let client_state = make_test_state(&tmp, "cli", "desktop");
        let (manifest, shared_ref, shared_hash, png_bytes) = seed_test_skills(&server_state);

        // Pre-populate shared_ref blob in client CAS so it must NOT be downloaded.
        client_state
            .put_verified_blob(&shared_hash, shared_ref.as_bytes())
            .unwrap();

        let bundle_hits = Arc::new(AtomicUsize::new(0));
        let file_hits = Arc::new(AtomicUsize::new(0));
        let last_bundle_hashes = Arc::new(Mutex::new(Vec::<String>::new()));

        let bh = Arc::clone(&bundle_hits);
        let fh = Arc::clone(&file_hits);
        let lbh = Arc::clone(&last_bundle_hashes);

        let app = crate::http_server::build_router(Arc::clone(&server_state), None).layer(
            axum::middleware::from_fn(move |req: Request<Body>, next: axum::middleware::Next| {
                let bh = Arc::clone(&bh);
                let fh = Arc::clone(&fh);
                let lbh = Arc::clone(&lbh);
                async move {
                    let path = req.uri().path().to_string();
                    if path == "/api/v2/skills/sync/bundle" {
                        bh.fetch_add(1, Ordering::Relaxed);
                        let (parts, body) = req.into_parts();
                        let bytes = to_bytes(body, 1024 * 1024).await.unwrap_or_default();
                        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                            if let Some(arr) = v.get("hashes").and_then(|a| a.as_array()) {
                                let hs: Vec<String> = arr
                                    .iter()
                                    .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                                    .collect();
                                *lbh.lock().unwrap() = hs;
                            }
                        }
                        return next.run(Request::from_parts(parts, Body::from(bytes))).await;
                    } else if path.contains("/file") {
                        fh.fetch_add(1, Ordering::Relaxed);
                    }
                    next.run(req).await
                }
            }),
        );
        let (remote_url, srv_handle) = spawn_axum_server(app).await;

        let client = build_mirror_http_client().unwrap();
        let auth = RemoteAuthHeaders::default();
        let mut baselines = HashMap::new();
        let mut logs = Vec::new();
        let tid = "test-skill-pull-bundle";
        client_state.transfers.start_task(
            tid,
            "mirror_sync",
            "test sync",
            "sync",
            None,
            None,
            None,
            false,
        );

        let (pulled, changed) = sync_pull_skills_nonfatal(
            &client_state,
            &client,
            &remote_url,
            &auth,
            "edge-pc",
            None,
            manifest.clone(),
            true,
            Some(tid),
            &mut baselines,
            &mut logs,
        )
        .await;

        assert_eq!(pulled, 2, "logs: {logs:?}");
        assert!(changed);
        assert_eq!(bundle_hits.load(Ordering::Relaxed), 1);
        assert_eq!(file_hits.load(Ordering::Relaxed), 0);

        let requested = last_bundle_hashes.lock().unwrap().clone();
        assert!(
            !requested.contains(&shared_hash),
            "cached blob {shared_hash} should NOT be re-downloaded: {requested:?}"
        );
        assert_eq!(requested.len(), 3); // alpha SKILL.md, alpha icon.png, beta SKILL.md

        let snap = client_state.transfers.snapshot_with_jobs(&[]);
        let task = snap.tasks.iter().find(|t| t.id == tid).unwrap();
        assert!(task.transferred_bytes > 0, "expected recorded download bytes > 0");

        let engine = client_state.lock_engine().unwrap();
        let local_manifest = engine.get_skills_manifest(None).unwrap().skills;
        for rem in &manifest {
            let loc = local_manifest.iter().find(|s| s.slug == rem.slug).unwrap();
            assert_eq!(loc.content_hash, rem.content_hash);
        }
        let (_, pulled_png) = engine
            .read_skill_file_bytes("alpha-skill", "assets/icon.png")
            .unwrap();
        assert_eq!(pulled_png, png_bytes);

        srv_handle.abort();
    }

    #[tokio::test]
    async fn pull_skills_falls_back_to_concurrent_file_downloads_on_404() {
        let tmp = TempDir::new().unwrap();
        let server_state = make_test_state(&tmp, "srv", "server");
        let client_state = make_test_state(&tmp, "cli", "desktop");
        let (manifest, shared_ref, shared_hash, png_bytes) = seed_test_skills(&server_state);

        // Pre-populate shared_ref blob locally.
        client_state
            .put_verified_blob(&shared_hash, shared_ref.as_bytes())
            .unwrap();

        let bundle_hits = Arc::new(AtomicUsize::new(0));
        let file_hits = Arc::new(AtomicUsize::new(0));
        let bh = Arc::clone(&bundle_hits);
        let fh = Arc::clone(&file_hits);

        let app = crate::http_server::build_router(Arc::clone(&server_state), None).layer(
            axum::middleware::from_fn(move |req: Request<Body>, next: axum::middleware::Next| {
                let bh = Arc::clone(&bh);
                let fh = Arc::clone(&fh);
                async move {
                    let path = req.uri().path().to_string();
                    if path == "/api/v2/skills/sync/bundle" {
                        bh.fetch_add(1, Ordering::Relaxed);
                        return Response::builder()
                            .status(StatusCode::NOT_FOUND)
                            .body(Body::from("not found"))
                            .unwrap();
                    }
                    if path.contains("/file") {
                        fh.fetch_add(1, Ordering::Relaxed);
                    }
                    next.run(req).await
                }
            }),
        );
        let (remote_url, srv_handle) = spawn_axum_server(app).await;

        let client = build_mirror_http_client().unwrap();
        let auth = RemoteAuthHeaders::default();
        let mut baselines = HashMap::new();
        let mut logs = Vec::new();
        let tid = "test-skill-pull-fallback";
        client_state.transfers.start_task(
            tid,
            "mirror_sync",
            "test fallback",
            "sync",
            None,
            None,
            None,
            false,
        );

        let (pulled, changed) = sync_pull_skills_nonfatal(
            &client_state,
            &client,
            &remote_url,
            &auth,
            "edge-pc",
            None,
            manifest.clone(),
            true,
            Some(tid),
            &mut baselines,
            &mut logs,
        )
        .await;

        assert_eq!(pulled, 2, "logs: {logs:?}");
        assert!(changed);
        assert_eq!(bundle_hits.load(Ordering::Relaxed), 1);
        assert_eq!(file_hits.load(Ordering::Relaxed), 3); // shared_ref skipped!

        let snap = client_state.transfers.snapshot_with_jobs(&[]);
        let task = snap.tasks.iter().find(|t| t.id == tid).unwrap();
        assert!(task.transferred_bytes > 0);

        let engine = client_state.lock_engine().unwrap();
        let local_manifest = engine.get_skills_manifest(None).unwrap().skills;
        for rem in &manifest {
            let loc = local_manifest.iter().find(|s| s.slug == rem.slug).unwrap();
            assert_eq!(loc.content_hash, rem.content_hash);
        }
        let (_, pulled_png) = engine
            .read_skill_file_bytes("alpha-skill", "assets/icon.png")
            .unwrap();
        assert_eq!(pulled_png, png_bytes);

        srv_handle.abort();
    }

    #[tokio::test]
    async fn pull_skills_rejects_tampered_blob_bytes_cleanly() {
        let tmp = TempDir::new().unwrap();
        let client_state = make_test_state(&tmp, "cli", "desktop");

        let real_bytes = b"--- \nname: Tampered\n---\nAuthentic body";
        let real_hash = CasStore::hash_bytes(real_bytes);

        let mut zip_buf = Vec::new();
        {
            let mut zw = ZipWriter::new(std::io::Cursor::new(&mut zip_buf));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file(&real_hash, opts).unwrap();
            zw.write_all(b"TAMPERED_BYTES_DIFFERENT_HASH").unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = Arc::new(zip_buf);
        let zip_for_route = Arc::clone(&zip_bytes);

        let app = Router::new()
            .route(
                "/api/v2/skills/sync/bundle",
                post(move || {
                    let zb = Arc::clone(&zip_for_route);
                    async move {
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/zip")
                            .body(Body::from(zb.as_ref().clone()))
                            .unwrap()
                    }
                }),
            )
            .route(
                "/api/v2/skills/:slug/file",
                get(|| async move {
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from("ALSO_TAMPERED_FALLBACK"))
                        .unwrap()
                }),
            );
        let (remote_url, srv_handle) = spawn_axum_server(app).await;

        let manifest = vec![vault_core::SkillManifestEntry {
            slug: "tampered-skill".into(),
            scope: "global".into(),
            current_revision_no: 1,
            content_hash: "a".repeat(64),
            updated_at: Utc::now().to_rfc3339(),
            files: vec![vault_core::SkillManifestFileEntry {
                rel_path: "SKILL.md".into(),
                blake3_hash: real_hash.clone(),
                raw_size: real_bytes.len() as u64,
                mime_type: "text/markdown".into(),
                is_text: true,
                is_executable: false,
            }],
        }];

        let client = build_mirror_http_client().unwrap();
        let mut baselines = HashMap::new();
        let mut logs = Vec::new();
        let (pulled, changed) = sync_pull_skills_nonfatal(
            &client_state,
            &client,
            &remote_url,
            &RemoteAuthHeaders::default(),
            "edge-pc",
            None,
            manifest,
            true,
            None,
            &mut baselines,
            &mut logs,
        )
        .await;

        assert_eq!(pulled, 0);
        assert!(!changed);
        assert!(
            logs.iter().any(|(lvl, msg)| lvl == "warn" && msg.contains("BLAKE3")),
            "expected BLAKE3 warning in logs, got {logs:?}"
        );
        let cas = client_state.cas_snapshot().unwrap();
        assert!(cas.locate_existing_blob(&real_hash).unwrap().is_none());
        let engine = client_state.lock_engine().unwrap();
        assert!(engine.list_skills(None, None, false).unwrap().is_empty());

        srv_handle.abort();
    }

    #[tokio::test]
    async fn known_mirror_nodes_checkin_status_and_delete() {
        let tmp = TempDir::new().unwrap();
        let state = make_test_state(&tmp, "nas", "server");
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        // Invalid checkin (empty nodeId) -> 400
        let bad_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/mirror/nodes/checkin")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"nodeId":"","nodeName":"edge"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

        // Valid explicit checkin
        let ok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/mirror/nodes/checkin")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "nodeId": "edge-node-1",
                            "nodeName": "workstation-a",
                            "mode": "edge",
                            "platform": "windows",
                            "arch": "x86_64",
                            "version": "0.1.0 (abc1234)",
                            "lastAction": "sync:both",
                            "cacheBytes": 123456,
                            "pendingPlaceholders": 2
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);

        // Passive checkin via catalog-delta headers (including UTF-8 percent-encoded node name)
        let delta_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/sync/catalog-delta")
                    .header("x-vault-node-id", "edge-node-utf8")
                    .header("x-vault-node-name", urlencoded("主力机"))
                    .header("x-vault-node-mode", "edge")
                    .header("x-vault-node-platform", "windows")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(delta_resp.status(), StatusCode::OK);

        // GET /api/v2/mirror/status returns [self, remote_edge...]
        let status_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/mirror/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let status_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(status_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        let nodes = status_json["knownNodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0]["isSelf"], true);
        assert_eq!(nodes[0]["online"], true);
        assert!(nodes.iter().any(|n| n["nodeId"] == "edge-node-1"
            && n["nodeName"] == "workstation-a"
            && n["cacheBytes"] == 123456
            && n["pendingPlaceholders"] == 2
            && n["online"] == true));
        assert!(nodes.iter().any(|n| n["nodeId"] == "edge-node-utf8"
            && n["nodeName"] == "主力机"
            && n["lastAction"] == "catalog_delta"));

        // Refuse deleting self node
        let self_id = nodes[0]["nodeId"].as_str().unwrap().to_string();
        let del_self = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v2/mirror/nodes/{self_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_self.status(), StatusCode::BAD_REQUEST);

        // Delete remote node cleanly
        let del_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v2/mirror/nodes/edge-node-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);
        let del_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(del_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(del_json["ok"], true);
        assert_eq!(del_json["nodeId"], "edge-node-1");

        // Confirm edge-node-1 removed from status
        let status_after = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/mirror/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let after_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(status_after.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        let after_nodes = after_json["knownNodes"].as_array().unwrap();
        assert_eq!(after_nodes.len(), 2);
        assert!(!after_nodes.iter().any(|n| n["nodeId"] == "edge-node-1"));
    }

    #[test]
    fn extract_verified_skill_bundle_zip_blocks_duplicate_and_oversized_zip_bombs() {
        let tmp = TempDir::new().unwrap();
        let state = make_test_state(&tmp, "bomb", "desktop");

        let ok_bytes = b"authentic small skill file";
        let ok_hash = CasStore::hash_bytes(ok_bytes);
        let bomb_hash = "b".repeat(64);
        let after_hash = "c".repeat(64);

        let zip_path = tmp.path().join("bomb.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(BufWriter::new(file));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            // 1. Valid entry
            zw.start_file(&ok_hash, opts).unwrap();
            zw.write_all(ok_bytes).unwrap();

            // 2. Duplicate oversized zip-bomb entries using case-variant names
            // (ZipWriter rejects identical raw names, while extractor normalizes to lowercase).
            let zeros_1m = vec![0u8; 1024 * 1024];
            for name in [bomb_hash.clone(), bomb_hash.to_ascii_uppercase()] {
                zw.start_file(&name, opts).unwrap();
                for _ in 0..33 {
                    zw.write_all(&zeros_1m).unwrap();
                }
            }

            // 3. Entry past the 36 MiB total budget (5 MiB of zeros)
            zw.start_file(&after_hash, opts).unwrap();
            for _ in 0..5 {
                zw.write_all(&zeros_1m).unwrap();
            }
            zw.finish().unwrap();
        }

        let expected: HashSet<String> = [ok_hash.clone(), bomb_hash.clone(), after_hash.clone()]
            .into_iter()
            .collect();
        let (verified, warnings) =
            extract_verified_skill_bundle_zip(&state, &zip_path, expected, &HashMap::new()).unwrap();

        assert_eq!(verified, vec![ok_hash.clone()]);
        assert!(
            warnings.iter().any(|w| w.contains("上限")),
            "expected size-cap warning, got {warnings:?}"
        );
        let cas = state.cas_snapshot().unwrap();
        assert!(cas.locate_existing_blob(&ok_hash).unwrap().is_some());
        assert!(cas.locate_existing_blob(&bomb_hash).unwrap().is_none());
        assert!(cas.locate_existing_blob(&after_hash).unwrap().is_none());
    }

    #[test]
    fn extract_verified_skill_bundle_zip_handles_zst_stored_and_rejects_bad_zst() {
        let tmp = TempDir::new().unwrap();
        let src = make_test_state(&tmp, "src", "server");
        let dst = make_test_state(&tmp, "dst", "desktop");

        let ok_bytes = b"reusable skill markdown content ".repeat(40);
        let ok_hash = CasStore::hash_bytes(&ok_bytes);
        src.put_verified_blob(&ok_hash, &ok_bytes).unwrap();
        let (raw_zst, comp) = src.read_raw_blob_on_disk(&ok_hash).unwrap().unwrap();
        assert_eq!(comp, vault_core::CompressionKind::Zstd);

        let bad_hash = "d".repeat(64);
        let zip_path = tmp.path().join("zst_skill.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(BufWriter::new(file));
            let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file(format!("{ok_hash}.zst"), stored).unwrap();
            zw.write_all(&raw_zst).unwrap();
            // Duplicate plain entry with same hash must be ignored (deduped by stem)
            zw.start_file(&ok_hash, stored).unwrap();
            zw.write_all(b"should-be-ignored-duplicate").unwrap();
            // Corrupted hash mapping must fail closed
            zw.start_file(format!("{bad_hash}.zst"), stored).unwrap();
            zw.write_all(&raw_zst).unwrap();
            zw.finish().unwrap();
        }

        let expected: HashSet<String> = [ok_hash.clone(), bad_hash.clone()].into_iter().collect();
        let mut exp_sizes = HashMap::new();
        exp_sizes.insert(ok_hash.clone(), ok_bytes.len() as u64);
        let (verified, warnings) =
            extract_verified_skill_bundle_zip(&dst, &zip_path, expected, &exp_sizes).unwrap();
        assert_eq!(verified, vec![ok_hash.clone()]);
        assert_eq!(dst.read_blob_bytes(&ok_hash).unwrap(), ok_bytes);
        assert!(dst.cas_snapshot().unwrap().locate_existing_blob(&bad_hash).unwrap().is_none());
        assert!(warnings.iter().any(|w| w.contains("BLAKE3")));
    }

    #[test]
    fn proxy_checkin_filters_public_probes_cf_and_html() {
        assert!(should_trigger_proxy_checkin("desktop", true, "api/library", false, false));
        assert!(should_trigger_proxy_checkin("desktop", true, "api/auth/login", false, false));
        assert!(should_trigger_proxy_checkin("desktop", true, "api/auth/setup", false, false));

        assert!(!should_trigger_proxy_checkin("server", true, "api/library", false, false));
        assert!(!should_trigger_proxy_checkin("desktop", false, "api/library", false, false));
        assert!(!should_trigger_proxy_checkin("desktop", true, "api/library", true, false));
        assert!(!should_trigger_proxy_checkin("desktop", true, "api/library", false, true));
        assert!(!should_trigger_proxy_checkin("desktop", true, "api/health", false, false));
        assert!(!should_trigger_proxy_checkin("desktop", true, "api/v2/capabilities", false, false));
        assert!(!should_trigger_proxy_checkin("desktop", true, "api/auth/status", false, false));
        assert!(!should_trigger_proxy_checkin("desktop", true, "api/auth/logout", false, false));
        assert!(!should_trigger_proxy_checkin(
            "desktop",
            true,
            "api/v2/mirror/nodes/checkin",
            false,
            false
        ));
    }

    fn sample_png(seed: u8) -> Vec<u8> {
        let mut bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend(std::iter::repeat(seed).take(256));
        bytes.push(seed.wrapping_add(1));
        bytes.push(seed.wrapping_add(7));
        bytes
    }

    fn seed_test_reference_set(
        state: &Arc<AppState>,
        title: &str,
        tags: Vec<String>,
        png_a: &[u8],
        png_b: &[u8],
    ) -> (String, String, String, String, String) {
        let hash_a = CasStore::hash_bytes(png_a);
        let hash_b = CasStore::hash_bytes(png_b);
        state.put_verified_blob(&hash_a, png_a).unwrap();
        state.put_verified_blob(&hash_b, png_b).unwrap();
        let cas = state.cas_snapshot().unwrap();
        let (_, comp_a, stored_sz_a) = cas.locate_existing_blob(&hash_a).unwrap().unwrap();
        let (_, comp_b, stored_sz_b) = cas.locate_existing_blob(&hash_b).unwrap().unwrap();
        let stored_a = vault_core::StoredBlobInfo {
            blake3_hash: hash_a.clone(),
            raw_size: png_a.len() as u64,
            stored_size: stored_sz_a,
            compression: comp_a,
            deduplicated: true,
        };
        let stored_b = vault_core::StoredBlobInfo {
            blake3_hash: hash_b.clone(),
            raw_size: png_b.len() as u64,
            stored_size: stored_sz_b,
            compression: comp_b,
            deduplicated: true,
        };

        let engine = state.lock_engine().unwrap();
        let (asset_id, variant_id) = engine
            .db()
            .create_reference_asset(
                title,
                &format!("references/{title}"),
                "manual",
                &tags,
                Some("turnaround"),
                "Alice",
                "Default",
                "front side back sheet",
            )
            .unwrap();
        crate::v2_references::commit_uploaded_reference_image(
            &engine,
            &asset_id,
            &stored_a,
            "front.png",
            Some("add front"),
            Some("v1.0"),
            false,
        )
        .unwrap();
        crate::v2_references::commit_uploaded_reference_image(
            &engine,
            &asset_id,
            &stored_b,
            "back.png",
            Some("add back"),
            Some("v1.1"),
            false,
        )
        .unwrap();
        let active_ver_id = engine
            .db()
            .get_variant(&variant_id)
            .unwrap()
            .active_version_id
            .unwrap();
        (asset_id, variant_id, active_ver_id, hash_a, hash_b)
    }

    #[tokio::test]
    async fn sync_references_config_defaults_true_and_round_trips() {
        let tmp = TempDir::new().unwrap();
        let state = make_test_state(&tmp, "cfg", "desktop");
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/mirror/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json.get("syncReferences").and_then(|v| v.as_bool()), Some(true));

        let resp_off = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/v2/mirror/config")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"syncReferences":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_off.status(), StatusCode::OK);
        let body_off = to_bytes(resp_off.into_body(), 1024 * 1024).await.unwrap();
        let json_off: serde_json::Value = serde_json::from_slice(&body_off).unwrap();
        assert_eq!(json_off.get("syncReferences").and_then(|v| v.as_bool()), Some(false));

        let resp_on = app
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/v2/mirror/config")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"syncReferences":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_on.status(), StatusCode::OK);
        let body_on = to_bytes(resp_on.into_body(), 1024 * 1024).await.unwrap();
        let json_on: serde_json::Value = serde_json::from_slice(&body_on).unwrap();
        assert_eq!(json_on.get("syncReferences").and_then(|v| v.as_bool()), Some(true));
    }

    #[tokio::test]
    async fn catalog_delta_include_references_false_clears_reference_metas() {
        let tmp = TempDir::new().unwrap();
        let server_state = make_test_state(&tmp, "srv-ref", "server");
        let png_a = sample_png(11);
        let png_b = sample_png(22);
        seed_test_reference_set(
            &server_state,
            "Alice Ref",
            vec!["sheet".into()],
            &png_a,
            &png_b,
        );
        let future_cursor = (Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
        let app = crate::http_server::build_router(Arc::clone(&server_state), None);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v2/sync/catalog-delta?includeReferences=false&includeAllReferences=true&since={}",
                        urlencoded(&future_cursor)
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), 2 * 1024 * 1024).await.unwrap();
        let delta: CatalogDeltaSummary = serde_json::from_slice(&body).unwrap();
        assert!(delta.reference_metas.is_empty());
        assert!(delta.assets.iter().all(|a| a.kind != "reference"));
    }

    #[tokio::test]
    async fn mirror_pull_sync_backfills_hydrates_references_and_protects_eviction() {
        let tmp = TempDir::new().unwrap();
        let nas = make_test_state(&tmp, "nas", "server");
        let edge = make_test_state(&tmp, "edge", "desktop");

        let png_a = sample_png(31);
        let png_b = sample_png(47);
        let (ref_asset_id, ref_var_id, ref_ver_id, hash_a, hash_b) = seed_test_reference_set(
            &nas,
            "Alice Turnaround",
            vec!["三视图".into(), "官方".into()],
            &png_a,
            &png_b,
        );
        let _ = ref_asset_id;
        let nas_var = nas.lock_engine().unwrap().db().get_variant(&ref_var_id).unwrap();

        // Also seed a FileRole::Texture reference set so we can directly verify evict_mirror_cache_inner
        // forwards cfg.sync_references (v2_references.rs assigns FileRole::Thumbnail, which vault-core
        // always protects as thumbnails even when protect_references=false).
        let png_tex = sample_png(53);
        let tex_hash = CasStore::hash_bytes(&png_tex);
        nas.put_verified_blob(&tex_hash, &png_tex).unwrap();
        {
            let engine = nas.lock_engine().unwrap();
            let (tex_aid, _) = engine
                .db()
                .create_reference_asset(
                    "Alice Texture Ref",
                    "references/Alice Texture Ref",
                    "manual",
                    &[],
                    Some("concept"),
                    "Alice",
                    "Default",
                    "texture-role ref",
                )
                .unwrap();
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "ref-tex-stub-1".into(),
                    asset_id: Some(tex_aid),
                    variant_id: None,
                    character_name: "_参考图库".into(),
                    skin_name: "参考图集".into(),
                    variant_name: "Alice Texture Ref".into(),
                    variant_work_dir: "references/Alice Texture Ref".into(),
                    asset_kind: Some("reference".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1.0".into(),
                    message: "texture ref".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Import,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "nas".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "concept.png".into(),
                        blake3_hash: tex_hash.clone(),
                        raw_size: png_tex.len() as u64,
                        role: vault_core::FileRole::Texture,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
        }

        // Also seed an old model stub on NAS to confirm it is NOT auto-hydrated with references.
        let model_bytes = b"dummy model payload bytes for stub test";
        let model_hash = CasStore::hash_bytes(model_bytes);
        nas.put_verified_blob(&model_hash, model_bytes).unwrap();
        let model_ver_id = {
            let engine = nas.lock_engine().unwrap();
            let ch = engine.db().upsert_character("Bob", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
            let vr = engine
                .db()
                .upsert_variant(&sk.id, "Main", "models/bob", None, None, None, None, None)
                .unwrap();
            let v = engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "model-stub-1".into(),
                    asset_id: None,
                    variant_id: None,
                    character_name: "Bob".into(),
                    skin_name: "Default".into(),
                    variant_name: "Main".into(),
                    variant_work_dir: "models/bob".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "model".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Import,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "nas".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "model.bin".into(),
                        blake3_hash: model_hash.clone(),
                        raw_size: model_bytes.len() as u64,
                        role: vault_core::FileRole::Other,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            let _ = vr;
            v.id
        };

        let delta_saw_backfill = Arc::new(AtomicBool::new(false));
        let bundle_hits = Arc::new(AtomicUsize::new(0));
        let bundle_saw_zstd_hdr = Arc::new(AtomicBool::new(false));
        let single_blob_hits = Arc::new(AtomicUsize::new(0));

        let dsb = Arc::clone(&delta_saw_backfill);
        let bh = Arc::clone(&bundle_hits);
        let bzh = Arc::clone(&bundle_saw_zstd_hdr);
        let sbh = Arc::clone(&single_blob_hits);

        let app = crate::http_server::build_router(Arc::clone(&nas), None).layer(
            axum::middleware::from_fn(move |req: Request<Body>, next: axum::middleware::Next| {
                let dsb = Arc::clone(&dsb);
                let bh = Arc::clone(&bh);
                let bzh = Arc::clone(&bzh);
                let sbh = Arc::clone(&sbh);
                async move {
                    let path = req.uri().path();
                    let query = req.uri().query().unwrap_or("");
                    if path == "/api/v2/sync/catalog-delta" && query.contains("includeAllReferences=true") {
                        dsb.store(true, Ordering::Relaxed);
                    } else if path == "/api/blobs/download-bundle" {
                        bh.fetch_add(1, Ordering::Relaxed);
                        if req
                            .headers()
                            .get(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER)
                            .and_then(|v| v.to_str().ok())
                            == Some("1")
                        {
                            bzh.store(true, Ordering::Relaxed);
                        }
                    } else if path.starts_with("/api/blobs/") {
                        sbh.fetch_add(1, Ordering::Relaxed);
                    }
                    next.run(req).await
                }
            }),
        );
        let (remote_url, srv_handle) = spawn_axum_server(app).await;

        // Simulate an upgraded Edge Mirror with a future cursor AND 1 pre-existing local reference_meta row
        // (Finding #2: backfill must still run for all older NAS reference sets even when count >= 1!).
        {
            let engine = edge.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url.clone();
            cfg.sync_references = true;
            cfg.sync_skills = false;
            cfg.sync_glb_previews = false;
            engine.save_edge_mirror_config(&cfg).unwrap();

            let mut ms = engine.get_edge_mirror_state().unwrap();
            ms.last_catalog_delta_at = Some((Utc::now() + chrono::Duration::hours(2)).to_rfc3339());
            engine.save_edge_mirror_state(&ms).unwrap();

            engine
                .db()
                .create_reference_asset(
                    "Local Pre-existing Ref",
                    "references/Local Pre-existing Ref",
                    "manual",
                    &[],
                    Some("concept"),
                    "LocalChar",
                    "Default",
                    "already local",
                )
                .unwrap();
            assert_eq!(engine.db().list_all_reference_meta().unwrap().len(), 1);
        }

        let res = execute_mirror_sync_inner(Arc::clone(&edge), "pull".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(res.get("ok").and_then(|v| v.as_bool()), Some(true));
        // v1.0 (front.png), v1.1 (front.png + back.png), and ref-tex-stub-1 (concept.png) hydrate;
        // front.png is deduped so cachedReferenceBlobs == 3.
        assert_eq!(res.get("hydratedReferences").and_then(|v| v.as_u64()), Some(3));
        assert_eq!(res.get("cachedReferenceBlobs").and_then(|v| v.as_u64()), Some(3));
        assert!(delta_saw_backfill.load(Ordering::Relaxed));
        assert_eq!(bundle_hits.load(Ordering::Relaxed), 1);
        assert!(bundle_saw_zstd_hdr.load(Ordering::Relaxed));
        assert_eq!(single_blob_hits.load(Ordering::Relaxed), 0);

        // Verify backfill marker recorded for this remote.
        {
            let engine = edge.lock_engine().unwrap();
            let prefs = load_mirror_prefs(&engine);
            let rk = normalize_remote_key(&remote_url);
            assert!(prefs.references_backfilled_remotes.iter().any(|k| k == &rk));
        }

        // Verify local reference metadata, cover slots, active_version_id, asset kind, commit promotion, and bytes.
        assert_eq!(edge.read_blob_bytes(&hash_a).unwrap(), png_a);
        assert_eq!(edge.read_blob_bytes(&hash_b).unwrap(), png_b);
        {
            let engine = edge.lock_engine().unwrap();
            let local_ver = engine.db().get_version(&ref_ver_id).unwrap();
            assert_eq!(local_ver.sync_state, CommitSyncState::Complete);
            let (local_aid, local_vid) = engine.db().resolve_asset_ids(&local_ver.variant_id).unwrap();
            let local_asset = engine.db().get_asset_record(&local_aid).unwrap();
            assert_eq!(local_asset.kind, "reference");
            assert_eq!(local_asset.name, "Alice Turnaround");
            let meta = engine.db().get_reference_meta(&local_aid).unwrap().unwrap();
            assert_eq!(meta.ref_type, "turnaround");
            assert_eq!(meta.character_name, "Alice");
            assert_eq!(meta.skin_name, "Default");
            assert_eq!(meta.notes, "front side back sheet");
            let local_var = engine
                .db()
                .get_variant(local_vid.as_deref().unwrap())
                .unwrap();
            assert_eq!(local_var.active_version_id.as_deref(), Some(ref_ver_id.as_str()));
            assert_eq!(local_var.thumbnail_path, nas_var.thumbnail_path);
            assert_eq!(
                local_var.secondary_thumbnail_path,
                nas_var.secondary_thumbnail_path
            );
            assert!(local_var.thumbnail_path.is_some());
            assert!(local_var.secondary_thumbnail_path.is_some());
            assert_ne!(local_var.thumbnail_path, local_var.secondary_thumbnail_path);
            assert!(engine.db().get_version(&model_ver_id).is_err());
        }

        // Finding #1: verify GET /api/v2/references (list_references_v2) surfaces v1.1 with 2 images.
        let list_v11 = edge
            .list_references_v2(crate::v2_references::ListReferencesQuery::default())
            .unwrap();
        let alice_v11 = list_v11
            .references
            .iter()
            .find(|r| r.title == "Alice Turnaround")
            .unwrap();
        assert_eq!(alice_v11.active_version_id.as_deref(), Some(ref_ver_id.as_str()));
        assert_eq!(alice_v11.images.len(), 2);

        // Add v1.2 (a 3rd image sorted first alphabetically: "00_cover.png") on NAS and run a second sync.
        let png_c = sample_png(59);
        let hash_c = CasStore::hash_bytes(&png_c);
        nas.put_verified_blob(&hash_c, &png_c).unwrap();
        let (v12_id, nas_var_v12) = {
            let cas = nas.cas_snapshot().unwrap();
            let (_, comp_c, stored_sz_c) = cas.locate_existing_blob(&hash_c).unwrap().unwrap();
            let stored_c = vault_core::StoredBlobInfo {
                blake3_hash: hash_c.clone(),
                raw_size: png_c.len() as u64,
                stored_size: stored_sz_c,
                compression: comp_c,
                deduplicated: true,
            };
            let engine = nas.lock_engine().unwrap();
            crate::v2_references::commit_uploaded_reference_image(
                &engine,
                &ref_asset_id,
                &stored_c,
                "00_cover.png",
                Some("add cover"),
                Some("v1.2"),
                false,
            )
            .unwrap();
            let nv = engine.db().get_variant(&ref_var_id).unwrap();
            (nv.active_version_id.clone().unwrap(), nv)
        };
        // Reset Edge cursor slightly earlier than now (since the initial test used +2h future cursor).
        {
            let engine = edge.lock_engine().unwrap();
            let mut ms = engine.get_edge_mirror_state().unwrap();
            ms.last_catalog_delta_at = Some((Utc::now() - chrono::Duration::minutes(5)).to_rfc3339());
            engine.save_edge_mirror_state(&ms).unwrap();
        }
        let res2 = execute_mirror_sync_inner(Arc::clone(&edge), "pull".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(res2.get("hydratedReferences").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(res2.get("cachedReferenceBlobs").and_then(|v| v.as_u64()), Some(1));
        let list_v12 = edge
            .list_references_v2(crate::v2_references::ListReferencesQuery::default())
            .unwrap();
        let alice_v12 = list_v12
            .references
            .iter()
            .find(|r| r.title == "Alice Turnaround")
            .unwrap();
        assert_eq!(alice_v12.active_version_id.as_deref(), Some(v12_id.as_str()));
        assert_eq!(alice_v12.images.len(), 3);
        {
            let engine = edge.lock_engine().unwrap();
            let lv = engine
                .db()
                .get_variant(&alice_v12.variant_id)
                .unwrap();
            assert_eq!(lv.thumbnail_path, nas_var_v12.thumbnail_path);
            assert_eq!(lv.thumbnail_path.as_deref(), Some(format!("/api/blobs/{hash_c}").as_str()));
            assert_eq!(lv.secondary_thumbnail_path, nas_var_v12.secondary_thumbnail_path);
        }

        // LRU eviction protects ALL reference blobs (both FileRole::Thumbnail & FileRole::Texture)
        // when syncReferences=true, and evicts ALL 4 when syncReferences=false (Finding #3).
        let evict_protected = evict_mirror_cache_inner(
            &edge,
            MirrorEvictRequest {
                target_bytes: Some(0),
                dry_run: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(evict_protected.evicted_blobs, 0);

        {
            let engine = edge.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.sync_references = false;
            engine.save_edge_mirror_config(&cfg).unwrap();
        }
        let evict_unprotected = evict_mirror_cache_inner(
            &edge,
            MirrorEvictRequest {
                target_bytes: Some(0),
                dry_run: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(evict_unprotected.evicted_blobs, 4);

        // Toggling syncReferences false -> true clears the backfill marker for this remote.
        let _ = save_mirror_config_json(
            &edge,
            MirrorConfigUpdateRequest {
                sync_references: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        {
            let engine = edge.lock_engine().unwrap();
            let prefs = load_mirror_prefs(&engine);
            let rk = normalize_remote_key(&remote_url);
            assert!(!prefs.references_backfilled_remotes.iter().any(|k| k == &rk));
        }

        srv_handle.abort();
    }

    #[tokio::test]
    async fn mirror_pull_references_falls_back_when_bundle_returns_404() {
        let tmp = TempDir::new().unwrap();
        let nas = make_test_state(&tmp, "nas404", "server");
        let edge = make_test_state(&tmp, "edge404", "desktop");

        let png_a = sample_png(61);
        let png_b = sample_png(73);
        let (_aid, _vid, ref_ver_id, hash_a, hash_b) =
            seed_test_reference_set(&nas, "Fallback Ref", vec!["fallback".into()], &png_a, &png_b);

        let bundle_hits = Arc::new(AtomicUsize::new(0));
        let single_hits = Arc::new(AtomicUsize::new(0));
        let bh = Arc::clone(&bundle_hits);
        let sh = Arc::clone(&single_hits);

        let app = crate::http_server::build_router(Arc::clone(&nas), None).layer(
            axum::middleware::from_fn(move |req: Request<Body>, next: axum::middleware::Next| {
                let bh = Arc::clone(&bh);
                let sh = Arc::clone(&sh);
                async move {
                    let path = req.uri().path();
                    if path == "/api/blobs/download-bundle" {
                        bh.fetch_add(1, Ordering::Relaxed);
                        return Response::builder()
                            .status(StatusCode::NOT_FOUND)
                            .body(Body::from("not found"))
                            .unwrap();
                    }
                    if path.starts_with("/api/blobs/") {
                        sh.fetch_add(1, Ordering::Relaxed);
                    }
                    next.run(req).await
                }
            }),
        );
        let (remote_url, srv_handle) = spawn_axum_server(app).await;

        {
            let engine = edge.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url;
            cfg.sync_references = false; // explicit direction="references" still pulls refs
            engine.save_edge_mirror_config(&cfg).unwrap();
        }

        let res =
            execute_mirror_sync_inner(Arc::clone(&edge), "references".into(), Some(false), false, None)
                .await
                .unwrap();
        assert_eq!(res.get("hydratedReferences").and_then(|v| v.as_u64()), Some(2));
        assert_eq!(res.get("cachedReferenceBlobs").and_then(|v| v.as_u64()), Some(2));
        assert_eq!(bundle_hits.load(Ordering::Relaxed), 1);
        assert_eq!(single_hits.load(Ordering::Relaxed), 2);
        assert_eq!(edge.read_blob_bytes(&hash_a).unwrap(), png_a);
        assert_eq!(edge.read_blob_bytes(&hash_b).unwrap(), png_b);
        assert_eq!(
            edge.lock_engine().unwrap().db().get_version(&ref_ver_id).unwrap().sync_state,
            CommitSyncState::Complete
        );

        srv_handle.abort();
    }

    #[tokio::test]
    async fn remote_proxy_blob_cache_hit_miss_tamper_bypass_and_toggle() {
        let valid_hash = "A".repeat(64);
        assert_eq!(
            extract_proxy_blob_hash(&format!("api/blobs/{valid_hash}")),
            Some("a".repeat(64))
        );
        assert_eq!(extract_proxy_blob_hash(&format!("api/blobs/{valid_hash}/meta")), None);
        assert_eq!(extract_proxy_blob_hash("api/blobs/short"), None);
        assert!(proxy_blob_query_allows_cache(None));
        assert!(proxy_blob_query_allows_cache(Some("token=abc")));
        assert!(!proxy_blob_query_allows_cache(Some("download=1")));
        assert!(!proxy_blob_query_allows_cache(Some("foo=1&FileName=a.png")));
        assert!(!proxy_blob_query_allows_cache(Some("%64ownload=1")));
        assert_eq!(crate::image_meta::sniff_content_type(b"\x89PNG\r\n\x1a\nxxxx"), "image/png");
        assert_eq!(crate::image_meta::sniff_content_type(b"\xFF\xD8\xFF\xE0"), "image/jpeg");
        assert_eq!(crate::image_meta::sniff_content_type(b"RIFF1234WEBP"), "image/webp");
        assert_eq!(crate::image_meta::sniff_content_type(b"BM1234"), "image/bmp");
        assert_eq!(crate::image_meta::sniff_content_type(b"GIF89a"), "image/gif");
        assert_eq!(crate::image_meta::sniff_content_type(b"DDS "), "image/vnd-ms.dds");
        assert_eq!(crate::image_meta::sniff_content_type(b"glTF\x02\x00\x00\x00"), "model/gltf-binary");
        assert_eq!(crate::image_meta::sniff_content_type(b"unknown"), "application/octet-stream");

        let tmp = TempDir::new().unwrap();
        let desktop = make_test_state(&tmp, "desk-proxy", "desktop");

        let png1 = sample_png(91);
        let h1 = CasStore::hash_bytes(&png1);
        let png2 = sample_png(92);
        let h2 = CasStore::hash_bytes(&png2);
        let png3 = sample_png(94);
        let h3 = CasStore::hash_bytes(&png3);
        let bad_bytes = sample_png(93);
        let bad_hash = "b".repeat(64);
        assert_ne!(CasStore::hash_bytes(&bad_bytes), bad_hash);

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_mw = Arc::clone(&hits);
        let p1 = png1.clone();
        let p2 = png2.clone();
        let p3 = png3.clone();
        let bb = bad_bytes.clone();
        let h1_r = h1.clone();
        let h2_r = h2.clone();
        let h3_r = h3.clone();
        let bad_r = bad_hash.clone();

        let upstream = Router::new().route(
            "/api/blobs/:hash",
            get(move |Path(hash): Path<String>| {
                let hits_mw = Arc::clone(&hits_mw);
                let p1 = p1.clone();
                let p2 = p2.clone();
                let p3 = p3.clone();
                let bb = bb.clone();
                let h1_r = h1_r.clone();
                let h2_r = h2_r.clone();
                let h3_r = h3_r.clone();
                let bad_r = bad_r.clone();
                async move {
                    hits_mw.fetch_add(1, Ordering::Relaxed);
                    let payload = if hash == h1_r {
                        p1
                    } else if hash == h2_r {
                        p2
                    } else if hash == h3_r {
                        p3
                    } else if hash == bad_r {
                        bb
                    } else {
                        return Response::builder()
                            .status(StatusCode::NOT_FOUND)
                            .body(Body::empty())
                            .unwrap();
                    };
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "image/png")
                        .header(header::CONTENT_LENGTH, payload.len().to_string())
                        .body(Body::from(payload))
                        .unwrap()
                }
            }),
        );
        let (remote_url, srv_handle) = spawn_axum_server(upstream).await;

        {
            let engine = desktop.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url;
            cfg.sync_references = true;
            engine.save_edge_mirror_config(&cfg).unwrap();
        }

        let app = crate::http_server::build_router(Arc::clone(&desktop), None);

        // 1. First GET -> MISS, writes verified PNG into local CAS.
        let r1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{h1}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);
        assert_eq!(r1.headers().get("x-vault-local-cache").and_then(|v| v.to_str().ok()), Some("MISS"));
        let b1 = to_bytes(r1.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&b1[..], &png1[..]);
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        assert!(desktop.cas_snapshot().unwrap().locate_existing_blob(&h1).unwrap().is_some());

        // 2. Second GET -> streamed HIT from local CAS with ETag and ZERO upstream requests.
        let r2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{h1}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);
        assert_eq!(r2.headers().get("x-vault-local-cache").and_then(|v| v.to_str().ok()), Some("HIT"));
        assert_eq!(r2.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()), Some("image/png"));
        assert_eq!(
            r2.headers().get(header::ETAG).and_then(|v| v.to_str().ok()),
            Some(format!("\"{h1}\"").as_str())
        );
        let b2 = to_bytes(r2.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&b2[..], &png1[..]);
        assert_eq!(hits.load(Ordering::Relaxed), 1);

        // 3. HEAD -> HIT with empty body, Content-Length, and ETag (zero body read).
        let r_head = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{h1}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_head.status(), StatusCode::OK);
        assert_eq!(r_head.headers().get("x-vault-local-cache").and_then(|v| v.to_str().ok()), Some("HIT"));
        assert_eq!(
            r_head.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()),
            Some(png1.len().to_string().as_str())
        );
        assert_eq!(
            r_head.headers().get(header::ETAG).and_then(|v| v.to_str().ok()),
            Some(format!("\"{h1}\"").as_str())
        );
        assert!(to_bytes(r_head.into_body(), 1024).await.unwrap().is_empty());
        assert_eq!(hits.load(Ordering::Relaxed), 1);

        // 3b. Write-through preserves an already-pinned (pinned = 1) LRU row (Finding #5).
        {
            let engine = desktop.lock_engine().unwrap();
            engine.touch_blob_lru(&h3, Some(true)).unwrap();
        }
        let r_pin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{h3}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_pin.status(), StatusCode::OK);
        let _ = to_bytes(r_pin.into_body(), 1024 * 1024).await.unwrap();
        let pinned_flag: i64 = desktop
            .lock_engine()
            .unwrap()
            .db()
            .connection()
            .query_row(
                "SELECT pinned FROM blob_access_lru WHERE blake3_hash = ?1",
                [h3.as_str()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pinned_flag, 1);
        let hits_before_bypass = hits.load(Ordering::Relaxed);

        // 4. Range and ?download=1 bypass local short-circuit cleanly.
        let r_range = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{h1}"))
                    .header(header::RANGE, "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_range.status(), StatusCode::OK);
        assert!(r_range.headers().get("x-vault-local-cache").is_none());
        let _ = to_bytes(r_range.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(hits.load(Ordering::Relaxed), hits_before_bypass + 1);

        let r_dl = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{h1}?download=1"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_dl.status(), StatusCode::OK);
        assert!(r_dl.headers().get("x-vault-local-cache").is_none());
        let _ = to_bytes(r_dl.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(hits.load(Ordering::Relaxed), hits_before_bypass + 2);

        // 5. Tampered upstream bytes whose BLAKE3 != hash MUST NOT be cached.
        let r_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{bad_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_bad.status(), StatusCode::OK);
        assert_eq!(r_bad.headers().get("x-vault-local-cache").and_then(|v| v.to_str().ok()), Some("MISS"));
        let _ = to_bytes(r_bad.into_body(), 1024 * 1024).await.unwrap();
        assert!(desktop.cas_snapshot().unwrap().locate_existing_blob(&bad_hash).unwrap().is_none());

        // 6. When syncReferences == false, MISS does NOT write-through cache.
        {
            let engine = desktop.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.sync_references = false;
            engine.save_edge_mirror_config(&cfg).unwrap();
        }
        let r_nocache = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/remote-proxy/api/blobs/{h2}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_nocache.status(), StatusCode::OK);
        assert_eq!(
            r_nocache.headers().get("x-vault-local-cache").and_then(|v| v.to_str().ok()),
            Some("MISS")
        );
        let _ = to_bytes(r_nocache.into_body(), 1024 * 1024).await.unwrap();
        assert!(desktop.cas_snapshot().unwrap().locate_existing_blob(&h2).unwrap().is_none());

        srv_handle.abort();
    }

    #[test]
    fn extract_verified_bundle_zip_enforces_total_decompressed_cap_on_zst() {
        let tmp = TempDir::new().unwrap();
        let src = make_test_state(&tmp, "zsrc", "server");
        let dst = make_test_state(&tmp, "zdst", "desktop");

        // Two highly compressible 16 MiB blobs -> tiny wire .zst frames, 32 MiB decompressed total.
        let mut raw_a = vec![b'A'; 16 * 1024 * 1024];
        raw_a[0] = 1;
        let mut raw_b = vec![b'B'; 16 * 1024 * 1024];
        raw_b[0] = 2;
        let hash_a = CasStore::hash_bytes(&raw_a);
        let hash_b = CasStore::hash_bytes(&raw_b);
        src.put_verified_blob(&hash_a, &raw_a).unwrap();
        src.put_verified_blob(&hash_b, &raw_b).unwrap();
        let (zst_a, comp_a) = src.read_raw_blob_on_disk(&hash_a).unwrap().unwrap();
        let (zst_b, comp_b) = src.read_raw_blob_on_disk(&hash_b).unwrap().unwrap();
        assert_eq!(comp_a, vault_core::CompressionKind::Zstd);
        assert_eq!(comp_b, vault_core::CompressionKind::Zstd);
        assert!((zst_a.len() + zst_b.len()) < 1024 * 1024);

        let zip_path = tmp.path().join("zst_total_cap.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(BufWriter::new(file));
            let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file(format!("{hash_a}.zst"), stored).unwrap();
            zw.write_all(&zst_a).unwrap();
            zw.start_file(format!("{hash_b}.zst"), stored).unwrap();
            zw.write_all(&zst_b).unwrap();
            zw.finish().unwrap();
        }

        let expected: HashSet<String> = [hash_a.clone(), hash_b.clone()].into_iter().collect();
        // Empty expected_sizes + 20 MiB total cap: first 16 MiB blob fits, second MUST fail cap.
        let (verified, warnings) = extract_verified_bundle_zip_with_limits(
            &dst,
            &zip_path,
            expected,
            &HashMap::new(),
            BundleExtractLimits {
                max_entry_bytes: 20 * 1024 * 1024,
                max_total_extracted_bytes: 20 * 1024 * 1024,
                label: "参考图",
            },
        )
        .unwrap();
        assert_eq!(verified, vec![hash_a.clone()]);
        assert!(!warnings.is_empty(), "expected decompressed-cap warning");
        let cas = dst.cas_snapshot().unwrap();
        assert!(cas.locate_existing_blob(&hash_a).unwrap().is_some());
        assert!(cas.locate_existing_blob(&hash_b).unwrap().is_none());
    }

    #[tokio::test]
    async fn remote_proxy_records_upload_bytes_only_when_upstream_reads_body() {
        let tmp = TempDir::new().unwrap();
        let payload = vec![0x33u8; 128 * 1024];

        // 1. Unreachable upstream: MUST record 0 upload bytes.
        let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);

        let desktop_dead = make_test_state(&tmp, "proxy_dead", "desktop");
        {
            let engine = desktop_dead.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = format!("http://127.0.0.1:{dead_port}");
            engine.save_edge_mirror_config(&cfg).unwrap();
        }
        let app_dead = crate::http_server::build_router(Arc::clone(&desktop_dead), None);
        let dead_resp = app_dead
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v2/remote-proxy/api/echo")
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .body(Body::from(payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dead_resp.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            desktop_dead.transfers.snapshot_with_jobs(&[]).upload_bytes_per_sec,
            0,
            "failed upstream connect must not record phantom upload bytes"
        );

        // 2. Live upstream reading full body: MUST send Content-Length and record exact bytes.
        let saw_content_length = Arc::new(Mutex::new(None::<u64>));
        let saw_cl_srv = Arc::clone(&saw_content_length);
        let upstream = Router::new().route(
            "/api/echo",
            post(move |headers: HeaderMap, body: Bytes| {
                let saw_cl_srv = Arc::clone(&saw_cl_srv);
                async move {
                    let cl = headers
                        .get(header::CONTENT_LENGTH)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok());
                    *saw_cl_srv.lock().unwrap() = cl;
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(body.len().to_string()))
                        .unwrap()
                }
            }),
        );
        let (remote_url, srv_handle) = spawn_axum_server(upstream).await;

        let desktop_live = make_test_state(&tmp, "proxy_live", "desktop");
        {
            let engine = desktop_live.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url;
            engine.save_edge_mirror_config(&cfg).unwrap();
        }
        let app_live = crate::http_server::build_router(Arc::clone(&desktop_live), None);
        let live_resp = app_live
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v2/remote-proxy/api/echo")
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .body(Body::from(payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(live_resp.status(), StatusCode::OK);
        let echoed = to_bytes(live_resp.into_body(), 1024).await.unwrap();
        assert_eq!(std::str::from_utf8(&echoed).unwrap(), payload.len().to_string());
        assert_eq!(*saw_content_length.lock().unwrap(), Some(payload.len() as u64));
        assert_eq!(
            desktop_live.transfers.snapshot_with_jobs(&[]).upload_bytes_per_sec,
            (payload.len() as u64) / 2
        );

        srv_handle.abort();
    }

    #[tokio::test]
    async fn mirror_sync_reconciles_deleted_variants_and_prevents_resurrection() {
        let tmp = TempDir::new().unwrap();
        let nas = make_test_state(&tmp, "del_nas", "server");
        let edge = make_test_state(&tmp, "del_edge", "desktop");

        // Seed two models on NAS: var_a (will stay RemoteStub on edge) and var_b (edge will add a local Complete commit).
        let bytes_a = b"model A payload bytes for delete reconciliation".to_vec();
        let hash_a = CasStore::hash_bytes(&bytes_a);
        nas.put_verified_blob(&hash_a, &bytes_a).unwrap();

        let bytes_b = b"model B payload bytes for delete reconciliation".to_vec();
        let hash_b = CasStore::hash_bytes(&bytes_b);
        nas.put_verified_blob(&hash_b, &bytes_b).unwrap();

        let (var_a_id, var_b_id) = {
            let engine = nas.lock_engine().unwrap();
            let ch = engine.db().upsert_character("DelChar", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
            let va = engine
                .db()
                .upsert_variant(&sk.id, "DelStub", "models/del_a", None, None, None, None, None)
                .unwrap();
            let vb = engine
                .db()
                .upsert_variant(&sk.id, "DelComplete", "models/del_b", None, None, None, None, None)
                .unwrap();

            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "nas-del-a-1".into(),
                    asset_id: Some(va.id.clone()),
                    variant_id: None,
                    character_name: "DelChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "DelStub".into(),
                    variant_work_dir: "models/del_a".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "a1".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "a.pmx".into(),
                        blake3_hash: hash_a.clone(),
                        raw_size: bytes_a.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("nas-del-a-1").unwrap();

            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "nas-del-b-1".into(),
                    asset_id: Some(vb.id.clone()),
                    variant_id: None,
                    character_name: "DelChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "DelComplete".into(),
                    variant_work_dir: "models/del_b".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "b1".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "b.pmx".into(),
                        blake3_hash: hash_b.clone(),
                        raw_size: bytes_b.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("nas-del-b-1").unwrap();

            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.pinned_asset_ids.push(va.id.clone());
            engine.save_edge_mirror_config(&cfg).unwrap();

            (va.id, vb.id)
        };

        let app = crate::http_server::build_router(Arc::clone(&nas), None);
        let (remote_url, srv_handle) = spawn_axum_server(app).await;

        {
            let engine = edge.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url.clone();
            cfg.sync_references = false;
            cfg.sync_skills = false;
            cfg.sync_glb_previews = false;
            cfg.pinned_asset_ids.push(var_a_id.clone());
            engine.save_edge_mirror_config(&cfg).unwrap();
        }

        // Initial pull populates both RemoteStub variants on edge with matching variant IDs.
        let pull_res = execute_mirror_sync_inner(Arc::clone(&edge), "pull".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(pull_res.get("ok").and_then(|v| v.as_bool()), Some(true));

        let fake_thumb_a = edge.cas_snapshot().unwrap().thumbnails_dir().join(format!("{var_a_id}.png"));
        std::fs::create_dir_all(fake_thumb_a.parent().unwrap()).unwrap();
        std::fs::write(&fake_thumb_a, sample_png(9)).unwrap();

        // Add a local Complete commit on edge for var_b to simulate unsynced local work.
        let local_b_bytes = b"edge local complete commit for model B".to_vec();
        let local_b_hash = CasStore::hash_bytes(&local_b_bytes);
        edge.put_verified_blob(&local_b_hash, &local_b_bytes).unwrap();
        let local_b_commit_id = "edge-local-b-complete".to_string();
        {
            let engine = edge.lock_engine().unwrap();
            assert!(engine.db().get_variant(&var_a_id).is_ok());
            assert!(engine.db().get_variant(&var_b_id).is_ok());
            let edge_node_id = engine.get_edge_mirror_config().unwrap().node_id;
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: local_b_commit_id.clone(),
                    asset_id: Some(var_b_id.clone()),
                    variant_id: None,
                    character_name: "DelChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "DelComplete".into(),
                    variant_work_dir: "models/del_b".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v2-local".into(),
                    message: "edge local complete".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: edge_node_id,
                    origin_node_name: "Edge".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "b_local.pmx".into(),
                        blake3_hash: local_b_hash.clone(),
                        raw_size: local_b_bytes.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit(&local_b_commit_id).unwrap();
        }

        // Delete both variants on NAS via service::delete_variant.
        nas.delete_variant(&var_a_id, true).unwrap();
        nas.delete_variant(&var_b_id, true).unwrap();
        {
            let engine = nas.lock_engine().unwrap();
            let nas_cfg = engine.get_edge_mirror_config().unwrap();
            assert!(
                !nas_cfg.pinned_asset_ids.contains(&var_a_id),
                "service::delete_variant must unpin deleted variant"
            );
        }

        // Verify NAS catalog-delta emits deletedVariantIds.
        let delta_json: serde_json::Value = reqwest::get(format!(
            "{remote_url}/api/v2/sync/catalog-delta?includeThumbnails=false&includeGlbPreviews=false&includeReferences=false"
        ))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
        let deleted_ids: Vec<String> = delta_json
            .get("deletedVariantIds")
            .and_then(|v| v.as_array())
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect();
        assert!(deleted_ids.contains(&var_a_id));
        assert!(deleted_ids.contains(&var_b_id));

        // Run full bidirectional mirror sync on edge.
        let sync_res = execute_mirror_sync_inner(Arc::clone(&edge), "both".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(sync_res.get("ok").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(sync_res.get("pushedCommits").and_then(|v| v.as_u64()), Some(0));

        // var_a (RemoteStub only) must be deleted locally, thumbnail removed, unpinned, with no bogus local tombstone.
        assert!(!fake_thumb_a.exists());
        {
            let engine = edge.lock_engine().unwrap();
            assert!(engine.db().get_variant(&var_a_id).is_err());
            let edge_cfg = engine.get_edge_mirror_config().unwrap();
            assert!(!edge_cfg.pinned_asset_ids.contains(&var_a_id));
            assert!(
                !engine
                    .db()
                    .list_deletion_tombstones("variant", None)
                    .unwrap()
                    .contains(&var_a_id)
            );
            // var_b (has local Complete commit) must be preserved locally.
            assert!(engine.db().get_variant(&var_b_id).is_ok());
            assert!(engine.db().get_version(&local_b_commit_id).is_ok());
        }

        // var_b must NOT have been re-uploaded / resurrected back onto NAS.
        {
            let engine = nas.lock_engine().unwrap();
            assert!(engine.db().get_variant(&var_b_id).is_err());
            assert!(engine.db().get_version(&local_b_commit_id).is_err());
        }

        srv_handle.abort();
    }

    #[tokio::test]
    async fn mirror_delete_then_recreate_same_workdir_preserves_new_variant() {
        let tmp = TempDir::new().unwrap();
        let nas = make_test_state(&tmp, "p0_nas", "server");
        let edge = make_test_state(&tmp, "p0_edge", "desktop");

        let bytes_old = b"old version pmx payload".to_vec();
        let hash_old = CasStore::hash_bytes(&bytes_old);
        nas.put_verified_blob(&hash_old, &bytes_old).unwrap();

        let v_old_id = {
            let engine = nas.lock_engine().unwrap();
            let ch = engine.db().upsert_character("ReChar", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
            let v_old = engine
                .db()
                .upsert_variant(&sk.id, "SameName", "models/re_same", None, None, None, None, None)
                .unwrap();
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "re-c-old".into(),
                    asset_id: Some(v_old.id.clone()),
                    variant_id: Some(v_old.id.clone()),
                    character_name: "ReChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "SameName".into(),
                    variant_work_dir: "models/re_same".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "old".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "old.pmx".into(),
                        blake3_hash: hash_old.clone(),
                        raw_size: bytes_old.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("re-c-old").unwrap();
            v_old.id
        };

        let app = crate::http_server::build_router(Arc::clone(&nas), None);
        let (remote_url, srv_handle) = spawn_axum_server(app).await;
        {
            let engine = edge.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url.clone();
            cfg.sync_references = false;
            cfg.sync_skills = false;
            cfg.sync_glb_previews = false;
            engine.save_edge_mirror_config(&cfg).unwrap();
        }

        // First pull gets V_OLD / C_OLD.
        let r1 = execute_mirror_sync_inner(Arc::clone(&edge), "pull".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(r1.get("ok").and_then(|v| v.as_bool()), Some(true));
        {
            let engine = edge.lock_engine().unwrap();
            assert!(engine.db().get_variant(&v_old_id).is_ok());
            assert!(engine.db().get_version("re-c-old").is_ok());
        }

        // Delete V_OLD on NAS, then recreate same work_dir/name with a new UUID V_NEW / C_NEW.
        nas.delete_variant(&v_old_id, true).unwrap();
        let bytes_new = b"recreated new version pmx payload".to_vec();
        let hash_new = CasStore::hash_bytes(&bytes_new);
        nas.put_verified_blob(&hash_new, &bytes_new).unwrap();
        let v_new_id = {
            let engine = nas.lock_engine().unwrap();
            let ch = engine.db().upsert_character("ReChar", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
            let v_new = engine
                .db()
                .upsert_variant(&sk.id, "SameName", "models/re_same", None, None, None, None, None)
                .unwrap();
            assert_ne!(v_new.id, v_old_id);
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "re-c-new".into(),
                    asset_id: Some(v_new.id.clone()),
                    variant_id: Some(v_new.id.clone()),
                    character_name: "ReChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "SameName".into(),
                    variant_work_dir: "models/re_same".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "new".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "new.pmx".into(),
                        blake3_hash: hash_new.clone(),
                        raw_size: bytes_new.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("re-c-new").unwrap();
            v_new.id
        };

        // Incremental pull MUST delete V_OLD first and cleanly insert V_NEW + C_NEW.
        let r2 = execute_mirror_sync_inner(Arc::clone(&edge), "pull".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(r2.get("ok").and_then(|v| v.as_bool()), Some(true));
        {
            let engine = edge.lock_engine().unwrap();
            assert!(engine.db().get_variant(&v_old_id).is_err());
            assert!(engine.db().get_version("re-c-old").is_err());
            assert!(engine.db().get_variant(&v_new_id).is_ok());
            let c_new = engine.db().get_version("re-c-new").unwrap();
            assert_eq!(c_new.variant_id, v_new_id);
        }

        srv_handle.abort();
    }

    #[tokio::test]
    async fn mirror_delete_cleans_hydrated_model_and_reference_set_and_sweeps_cas() {
        let tmp = TempDir::new().unwrap();
        let nas = make_test_state(&tmp, "hyd_nas", "server");
        let edge = make_test_state(&tmp, "hyd_edge", "desktop");

        let hyd_bytes = b"hydrated remote model payload bytes 12345".to_vec();
        let hyd_hash = CasStore::hash_bytes(&hyd_bytes);
        nas.put_verified_blob(&hyd_hash, &hyd_bytes).unwrap();

        let ref_bytes = sample_png(21);
        let ref_hash = CasStore::hash_bytes(&ref_bytes);
        nas.put_verified_blob(&ref_hash, &ref_bytes).unwrap();

        let (v_hyd_id, ref_aid, v_ref_id, v_ref0_id) = {
            let engine = nas.lock_engine().unwrap();
            let ch = engine.db().upsert_character("HydChar", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
            let v_hyd = engine
                .db()
                .upsert_variant(&sk.id, "HydModel", "models/hyd_model", None, None, None, None, None)
                .unwrap();
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "hyd-c1".into(),
                    asset_id: Some(v_hyd.id.clone()),
                    variant_id: Some(v_hyd.id.clone()),
                    character_name: "HydChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "HydModel".into(),
                    variant_work_dir: "models/hyd_model".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "hyd".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "hyd.pmx".into(),
                        blake3_hash: hyd_hash.clone(),
                        raw_size: hyd_bytes.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("hyd-c1").unwrap();

            let rch = engine.db().upsert_character("_参考图库", None, None, None).unwrap();
            let rsk = engine.db().upsert_skin(&rch.id, "参考图集", None, None).unwrap();
            let v_ref = engine
                .db()
                .upsert_variant(&rsk.id, "RefSet1", "refs/ref_set_1", None, None, None, None, None)
                .unwrap();
            let (ref_aid, _) = engine.db().resolve_asset_ids(&v_ref.id).unwrap();
            engine.db().set_asset_kind(&ref_aid, "reference").unwrap();
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "ref-hyd-c1".into(),
                    asset_id: Some(ref_aid.clone()),
                    variant_id: Some(v_ref.id.clone()),
                    character_name: "_参考图库".into(),
                    skin_name: "参考图集".into(),
                    variant_name: "RefSet1".into(),
                    variant_work_dir: "refs/ref_set_1".into(),
                    asset_kind: Some("reference".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "r1".into(),
                    message: "ref1".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "front.png".into(),
                        blake3_hash: ref_hash.clone(),
                        raw_size: ref_bytes.len() as u64,
                        role: vault_core::FileRole::Texture,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("ref-hyd-c1").unwrap();
            engine
                .db()
                .upsert_reference_meta(&ref_aid, "turnaround", "HydChar", "Default", "")
                .unwrap();

            // 0-version reference set must also keep NAS variant ID on Edge pull.
            let v_ref0 = engine
                .db()
                .upsert_variant(&rsk.id, "EmptyRef", "refs/empty_ref", None, None, None, None, None)
                .unwrap();
            let (ref0_aid, _) = engine.db().resolve_asset_ids(&v_ref0.id).unwrap();
            engine.db().set_asset_kind(&ref0_aid, "reference").unwrap();

            // Pin reference on NAS across all three pin lists to verify delete_reference_v2 unpins.
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.pinned_asset_ids.push(ref_aid.clone());
            cfg.pinned_branches.push(format!("{ref_aid}:main"));
            engine.save_edge_mirror_config(&cfg).unwrap();
            let mut prefs = load_mirror_prefs(&engine);
            prefs.pinned_targets.push(serde_json::json!({ "assetId": ref_aid }));
            prefs.pinned_targets.push(serde_json::json!({ "assetId": ref_aid, "branchName": "main" }));
            save_mirror_prefs(&engine, &prefs);

            (v_hyd.id, ref_aid, v_ref.id, v_ref0.id)
        };

        let app = crate::http_server::build_router(Arc::clone(&nas), None);
        let (remote_url, srv_handle) = spawn_axum_server(app).await;
        {
            let engine = edge.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url.clone();
            cfg.sync_references = true;
            cfg.sync_skills = false;
            cfg.sync_glb_previews = false;
            cfg.pinned_asset_ids.push(v_hyd_id.clone());
            cfg.pinned_branches.push(format!("{v_hyd_id}:main"));
            engine.save_edge_mirror_config(&cfg).unwrap();
            let mut prefs = load_mirror_prefs(&engine);
            prefs.pinned_targets.push(serde_json::json!({ "assetId": v_hyd_id }));
            save_mirror_prefs(&engine, &prefs);
        }

        let r1 = execute_mirror_sync_inner(Arc::clone(&edge), "pull".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(r1.get("ok").and_then(|v| v.as_bool()), Some(true));

        // Hydrate V_HYD on Edge (keeping remote origin_node_id == "nas").
        edge.put_verified_blob(&hyd_hash, &hyd_bytes).unwrap();
        edge.unpin_cas_hashes([hyd_hash.as_str()]);
        {
            let engine = edge.lock_engine().unwrap();
            engine.promote_remote_stub_commit("hyd-c1").unwrap();
            // Verify 0-version ref set preserved NAS variant ID.
            assert!(engine.db().get_variant(&v_ref0_id).is_ok());
            // Verify ref blob was auto-hydrated (or ensure present).
            assert!(engine.db().get_version("ref-hyd-c1").unwrap().origin_node_id == "nas");
        }
        edge.put_verified_blob(&ref_hash, &ref_bytes).unwrap();
        edge.unpin_cas_hashes([ref_hash.as_str()]);
        {
            let engine = edge.lock_engine().unwrap();
            let _ = engine.promote_remote_stub_commit("ref-hyd-c1");
            assert!(engine.cas().locate_existing_blob(&hyd_hash).unwrap().is_some());
            assert!(engine.cas().locate_existing_blob(&ref_hash).unwrap().is_some());
        }

        // Delete model, reference set, and 0-version reference set on NAS.
        nas.delete_variant(&v_hyd_id, true).unwrap();
        nas.delete_reference_v2(&ref_aid).unwrap();
        nas.delete_variant(&v_ref0_id, true).unwrap();
        {
            let engine = nas.lock_engine().unwrap();
            let nas_cfg = engine.get_edge_mirror_config().unwrap();
            assert!(!nas_cfg.pinned_asset_ids.contains(&ref_aid));
            assert!(nas_cfg.pinned_branches.is_empty());
            let nas_prefs = load_mirror_prefs(&engine);
            assert!(nas_prefs.pinned_targets.is_empty());
        }

        // Pull on Edge: hydrated model, hydrated reference set, and 0-version ref set must all be deleted,
        // unpinned everywhere, and CAS blobs swept immediately!
        let r2 = execute_mirror_sync_inner(Arc::clone(&edge), "both".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(r2.get("ok").and_then(|v| v.as_bool()), Some(true));
        {
            let engine = edge.lock_engine().unwrap();
            assert!(engine.db().get_variant(&v_hyd_id).is_err());
            assert!(engine.db().get_variant(&v_ref_id).is_err());
            assert!(engine.db().get_variant(&v_ref0_id).is_err());
            assert!(engine.cas().locate_existing_blob(&hyd_hash).unwrap().is_none());
            assert!(engine.cas().locate_existing_blob(&ref_hash).unwrap().is_none());
            let edge_cfg = engine.get_edge_mirror_config().unwrap();
            assert!(!edge_cfg.pinned_asset_ids.contains(&v_hyd_id));
            assert!(edge_cfg.pinned_branches.is_empty());
            let edge_prefs = load_mirror_prefs(&engine);
            assert!(edge_prefs.pinned_targets.is_empty());
        }

        srv_handle.abort();
    }

    #[tokio::test]
    async fn mirror_delete_divergent_pre_v043_variant_ids_via_deleted_commit_ids() {
        let tmp = TempDir::new().unwrap();
        let nas = make_test_state(&tmp, "div_nas", "server");
        let edge = make_test_state(&tmp, "div_edge", "desktop");

        let div_bytes = b"divergent remote model bytes".to_vec();
        let div_hash = CasStore::hash_bytes(&div_bytes);
        nas.put_verified_blob(&div_hash, &div_bytes).unwrap();
        edge.put_verified_blob(&div_hash, &div_bytes).unwrap();
        edge.unpin_cas_hashes([div_hash.as_str()]);

        let loc_bytes = b"divergent local-origin model bytes".to_vec();
        let loc_hash = CasStore::hash_bytes(&loc_bytes);
        nas.put_verified_blob(&loc_hash, &loc_bytes).unwrap();
        edge.put_verified_blob(&loc_hash, &loc_bytes).unwrap();
        edge.unpin_cas_hashes([loc_hash.as_str()]);

        let (nas_div_vid, nas_loc_vid) = {
            let engine = nas.lock_engine().unwrap();
            let ch = engine.db().upsert_character("DivChar", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
            let v1 = engine
                .db()
                .upsert_variant(&sk.id, "DivStub", "models/div_stub", None, None, None, None, None)
                .unwrap();
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "div-c1".into(),
                    asset_id: Some(v1.id.clone()),
                    variant_id: Some(v1.id.clone()),
                    character_name: "DivChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "DivStub".into(),
                    variant_work_dir: "models/div_stub".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "div1".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "div1.pmx".into(),
                        blake3_hash: div_hash.clone(),
                        raw_size: div_bytes.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("div-c1").unwrap();

            let v2 = engine
                .db()
                .upsert_variant(&sk.id, "DivLocal", "models/div_local", None, None, None, None, None)
                .unwrap();
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "div-c2".into(),
                    asset_id: Some(v2.id.clone()),
                    variant_id: Some(v2.id.clone()),
                    character_name: "DivChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "DivLocal".into(),
                    variant_work_dir: "models/div_local".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "div2".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "div2.pmx".into(),
                        blake3_hash: loc_hash.clone(),
                        raw_size: loc_bytes.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("div-c2").unwrap();
            (v1.id, v2.id)
        };

        // Pre-seed Edge with DIVERGENT local variant IDs (simulating pre-v0.4.3 Edge sync).
        let (edge_div_vid, edge_loc_vid) = {
            let engine = edge.lock_engine().unwrap();
            let edge_node_id = engine.get_edge_mirror_config().unwrap().node_id;
            let ch = engine.db().upsert_character("DivChar", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
            let v1_edge = engine
                .db()
                .upsert_variant_with_id(
                    Some("edge-random-div-1"),
                    &sk.id,
                    "DivStub",
                    "models/div_stub",
                    None,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
            assert_ne!(v1_edge.id, nas_div_vid);
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "div-c1".into(),
                    asset_id: Some(v1_edge.id.clone()),
                    variant_id: Some(v1_edge.id.clone()),
                    character_name: "DivChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "DivStub".into(),
                    variant_work_dir: "models/div_stub".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "div1".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "div1.pmx".into(),
                        blake3_hash: div_hash.clone(),
                        raw_size: div_bytes.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("div-c1").unwrap();

            let v2_edge = engine
                .db()
                .upsert_variant_with_id(
                    Some("edge-random-div-2"),
                    &sk.id,
                    "DivLocal",
                    "models/div_local",
                    None,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
            assert_ne!(v2_edge.id, nas_loc_vid);
            engine
                .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                    commit_id: "div-c2".into(),
                    asset_id: Some(v2_edge.id.clone()),
                    variant_id: Some(v2_edge.id.clone()),
                    character_name: "DivChar".into(),
                    skin_name: "Default".into(),
                    variant_name: "DivLocal".into(),
                    variant_work_dir: "models/div_local".into(),
                    asset_kind: Some("model".into()),
                    variant_tags: Vec::new(),
                    branch_name: "main".into(),
                    parent_commit_ids: Vec::new(),
                    version_label: "v1".into(),
                    message: "div2".into(),
                    is_release: false,
                    source_type: vault_core::SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: edge_node_id,
                    origin_node_name: "Edge".into(),
                    advance_branch_ref: true,
                    created_at: None,
                    files: vec![PlaceholderFileInput {
                        rel_path: "div2.pmx".into(),
                        blake3_hash: loc_hash.clone(),
                        raw_size: loc_bytes.len() as u64,
                        role: vault_core::FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: Vec::new(),
                    }],
                })
                .unwrap();
            engine.promote_remote_stub_commit("div-c2").unwrap();
            (v1_edge.id, v2_edge.id)
        };

        // Delete both on NAS.
        nas.delete_variant(&nas_div_vid, true).unwrap();
        nas.delete_variant(&nas_loc_vid, true).unwrap();

        let app = crate::http_server::build_router(Arc::clone(&nas), None);
        let (remote_url, srv_handle) = spawn_axum_server(app).await;
        {
            let engine = edge.lock_engine().unwrap();
            let mut cfg = engine.get_edge_mirror_config().unwrap();
            cfg.remote_url = remote_url;
            cfg.sync_references = false;
            cfg.sync_skills = false;
            cfg.sync_glb_previews = false;
            engine.save_edge_mirror_config(&cfg).unwrap();
        }

        let res = execute_mirror_sync_inner(Arc::clone(&edge), "both".into(), Some(false), false, None)
            .await
            .unwrap();
        assert_eq!(res.get("ok").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(res.get("pushedCommits").and_then(|v| v.as_u64()), Some(0));

        {
            let engine = edge.lock_engine().unwrap();
            assert!(engine.db().get_variant(&edge_div_vid).is_err());
            assert!(engine.cas().locate_existing_blob(&div_hash).unwrap().is_none());
            // Local-origin divergent variant is preserved locally and NOT pushed back to NAS.
            assert!(engine.db().get_variant(&edge_loc_vid).is_ok());
            assert!(engine.db().get_version("div-c2").is_ok());
        }
        {
            let engine = nas.lock_engine().unwrap();
            assert!(engine.db().get_variant(&nas_loc_vid).is_err());
            assert!(engine.db().get_version("div-c2").is_err());
        }

        srv_handle.abort();
    }
}
