use crate::service::{ApiError, AppState};
use crate::sync_client::{
    apply_remote_auth, hydrate_single_commit_from_remote_with_auth, push_version_to_nas,
    RemoteAuthHeaders,
};
use crate::api_types::SyncPushRequest;
use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;
use vault_core::{
    CatalogDeltaSummary, CommitSyncState, CreatePlaceholderCommitInput, EdgeMirrorConfig,
    EdgeMirrorMode, EdgeMirrorState, MirrorLogEntry, PendingCommitFileRecord, PlaceholderFileInput,
    PlaceholderProgressUpdate, RemoteStubCommitInput, SkillFileInput, UpsertSkillRevisionInput,
};

const EDGE_MIRROR_PREFS_KEY: &str = "edge_mirror_prefs";
const MAX_LOG_ENTRIES: usize = 120;

// -----------------------------------------------------------------------------
// Runtime State & Scheduler
// -----------------------------------------------------------------------------

pub struct EdgeMirrorRuntime {
    sync_lock: AsyncMutex<()>,
    running: AtomicBool,
    last_check: Mutex<Option<Instant>>,
    hydrate_locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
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

fn resolve_mirror_auth_headers(
    cfg: &EdgeMirrorConfig,
    prefs: &EdgeMirrorPrefs,
    settings_extra: Option<&HashMap<String, String>>,
) -> RemoteAuthHeaders {
    let api_token = {
        let t = cfg.remote_token.trim();
        if t.is_empty() { None } else { Some(t.to_string()) }
    };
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
    RemoteAuthHeaders {
        api_token,
        cf_access_client_id,
        cf_access_client_secret,
    }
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
        "remoteToken": "",
        "remoteTokenSet": has_token,
        "hasRemoteToken": has_token,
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
    pub pinned_asset_ids: Option<Vec<String>>,
    pub pinned_branches: Option<Vec<String>>,
    pub pinned_characters: Option<Vec<String>>,
    pub upload_mode: Option<String>,
    pub sync_mode: Option<String>,
    pub skill_sync_targets: Option<Vec<serde_json::Value>>,
    pub pinned_targets: Option<Vec<serde_json::Value>>,
}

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
            "/api/v2/mirror/hydrate/:commit_id",
            post(handle_hydrate_commit),
        )
        .route("/api/v2/mirror/evict", post(handle_evict_cache))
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
    let res = run_blocking(move || {
        let engine = state.lock_engine()?;
        let out = engine.create_placeholder_commit(req)?;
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
    Query(query): Query<CatalogDeltaQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let res = run_blocking(move || {
        let engine = state.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let mut delta = engine.get_catalog_delta_since(
            query.since.as_deref(),
            &cfg.node_id,
            &cfg.node_name,
        )?;
        if query.include_glb_previews == Some(false) {
            delta.preview_glbs.clear();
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

async fn handle_get_mirror_config(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let res = run_blocking(move || {
        let settings_extra = state.get_settings().ok().map(|s| s.extra);
        let engine = state.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let prefs = load_mirror_prefs(&engine);
        Ok(serialize_masked_config(&cfg, &prefs, settings_extra.as_ref()))
    })
    .await?;
    Ok(Json(res))
}

async fn handle_put_mirror_config(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MirrorConfigUpdateRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let res = run_blocking(move || {
        let settings_extra = state.get_settings().ok().map(|s| s.extra);
        let engine = state.lock_engine()?;
        let mut cfg = engine.get_edge_mirror_config()?;
        let mut prefs = load_mirror_prefs(&engine);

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
            cfg.remote_url = validate_mirror_remote_url(&url)?;
        }
        if req.clear_remote_token {
            cfg.remote_token.clear();
        } else if let Some(tok) = req.remote_token {
            let trimmed = tok.trim();
            // Never overwrite an existing token with blank or masked placeholder text
            if !trimmed.is_empty() && !trimmed.starts_with("****") {
                cfg.remote_token = trimmed.to_string();
            }
        }
        if let Some(cf_id) = req.cf_access_client_id {
            let trimmed = cf_id.trim();
            prefs.cf_access_client_id = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if req.clear_cf_access_secret {
            prefs.cf_access_client_secret = None;
        } else if let Some(cf_sec) = req.cf_access_client_secret {
            let trimmed = cf_sec.trim();
            if !trimmed.is_empty() && !trimmed.starts_with("****") {
                prefs.cf_access_client_secret = Some(trimmed.to_string());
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
        if let Some(st) = req.sync_thumbnails {
            cfg.sync_thumbnails = st;
        }
        if let Some(sg) = req.sync_glb_previews {
            cfg.sync_glb_previews = sg;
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

        let saved = engine.save_edge_mirror_config(&cfg)?;
        save_mirror_prefs(&engine, &prefs);
        Ok(serialize_masked_config(&saved, &prefs, settings_extra.as_ref()))
    })
    .await?;
    Ok(Json(res))
}

pub async fn get_mirror_status_json(
    state: &Arc<AppState>,
) -> Result<serde_json::Value, ApiError> {
    let running = state.mirror_runtime.is_running();
    let st = Arc::clone(state);
    run_blocking(move || {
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

        Ok(serde_json::json!({
            "nodeId": cfg.node_id,
            "nodeName": cfg.node_name,
            "mode": cfg.mode,
            "enabled": cfg.enabled,
            "running": running,
            "remoteUrl": cfg.remote_url,
            "syncIntervalMins": cfg.sync_interval_mins,
            "lastSyncAt": ms.last_sync_at,
            "lastSyncOk": ms.last_sync_ok,
            "lastSyncError": ms.last_sync_error,
            "nextSyncAt": next_sync_at,
            "pendingPlaceholders": placeholders.len() as u64,
            "remoteStubs": remote_stubs,
            "cachedBlobs": cached_blobs,
            "cacheBytes": cache_bytes,
            "maxCacheBytes": cfg.max_cache_bytes,
            "pinnedCount": pinned_count,
            "skillSyncSummary": ms.skill_sync_summary,
            "recentLog": ms.recent_log,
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
    let run_res = execute_mirror_sync_inner(
        Arc::clone(state),
        direction.unwrap_or_else(|| "both".to_string()),
        include_skills,
        hydrate_pinned.unwrap_or(true),
    )
    .await;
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
) -> Result<serde_json::Value, ApiError> {
    let dir = direction_raw.trim().to_ascii_lowercase();
    if !matches!(dir.as_str(), "both" | "push" | "pull") {
        return Err(ApiError::bad_request(format!(
            "Unsupported mirror sync direction '{}'; expected both|push|pull",
            direction_raw
        )));
    }
    let do_push = dir == "both" || dir == "push";
    let do_pull = dir == "both" || dir == "pull";

    let st_cfg = Arc::clone(&state);
    let (cfg, prev_state, prefs, settings_extra) = run_blocking(move || {
        let extra = st_cfg.get_settings().ok().map(|s| s.extra);
        let engine = st_cfg.lock_engine()?;
        Ok((
            engine.get_edge_mirror_config()?,
            engine.get_edge_mirror_state()?,
            load_mirror_prefs(&engine),
            extra,
        ))
    })
    .await?;
    let auth = resolve_mirror_auth_headers(&cfg, &prefs, settings_extra.as_ref());

    let remote_url = cfg.remote_url.trim().trim_end_matches('/').to_string();
    if remote_url.is_empty() {
        return Err(ApiError::bad_request(
            "尚未配置远端主节点地址 (remoteUrl)，请先在镜像设置中填写。",
        ));
    }
    let remote_key = normalize_remote_key(&remote_url);
    let include_skills = include_skills_opt.unwrap_or(cfg.sync_skills);
    let client = build_mirror_http_client()?;

    let mut pushed_commits: u64 = 0;
    let mut pulled_commits: u64 = 0;
    let mut hydrated_commits: u64 = 0;
    let mut pushed_skills: u64 = 0;
    let mut pulled_skills: u64 = 0;
    let mut logs: Vec<(String, String)> = Vec::new();
    let mut new_delta_cursor = prev_state.last_catalog_delta_at.clone();
    let mut skill_baselines: HashMap<String, SyncedSkillBaseline> = prefs
        .synced_skill_baselines
        .get(&remote_key)
        .cloned()
        .unwrap_or_default();
    let mut baselines_changed = false;

    // Fetch fresh remote skill manifest BEFORE deciding pushes so stale Edge skills NEVER overwrite newer Primary NAS skills.
    let mut remote_skill_manifest_opt: Option<Vec<vault_core::SkillManifestEntry>> =
        if include_skills && do_push {
            fetch_remote_skill_manifest(&client, &remote_url, &auth, &mut logs).await
        } else {
            None
        };

    // ---------- PUSH ----------
    if do_push {
        let st_local = Arc::clone(&state);
        let local_node_id = cfg.node_id.clone();
        let local_commits = run_blocking(move || {
            let engine = st_local.lock_engine()?;
            let vers = engine.db().list_all_versions_raw()?;
            let ids: Vec<String> = vers
                .into_iter()
                .filter(|v| {
                    v.sync_state == CommitSyncState::Complete
                        && (v.origin_node_id.is_empty() || v.origin_node_id == local_node_id)
                })
                .map(|v| v.id)
                .collect();
            Ok(ids)
        })
        .await?;

        // Ask remote catalog delta to skip commits already complete remotely
        let remote_complete_ids: HashSet<String> = match apply_mirror_auth(
            client.get(format!("{remote_url}/api/v2/sync/catalog-delta?includeThumbnails=false&includeGlbPreviews=false")),
            &auth,
        )
        .send()
        .await
        {
            Ok(r) if r.status().is_success() => r
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v.get("versions").and_then(|a| a.as_array()).cloned())
                .map(|arr| {
                    arr.into_iter()
                        .filter(|v| {
                            v.get("syncState")
                                .and_then(|s| s.as_str())
                                .unwrap_or("complete")
                                == "complete"
                        })
                        .filter_map(|v| v.get("id").and_then(|s| s.as_str()).map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            _ => HashSet::new(),
        };

        for vid in local_commits {
            if remote_complete_ids.contains(&vid) {
                continue;
            }
            match push_version_to_nas(
                Arc::clone(&state),
                SyncPushRequest {
                    version_id: vid.clone(),
                    remote_url: Some(remote_url.clone()),
                    api_token: if cfg.remote_token.trim().is_empty() {
                        None
                    } else {
                        Some(cfg.remote_token.clone())
                    },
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
                    remote_manifest,
                    &mut skill_baselines,
                    &mut logs,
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
    if do_pull {
        let mut qs = format!(
            "includeThumbnails={}&includeGlbPreviews={}",
            cfg.sync_thumbnails, cfg.sync_glb_previews
        );
        if let Some(ref since) = prev_state.last_catalog_delta_at {
            if !since.trim().is_empty() {
                qs.push_str(&format!("&since={}", urlencoded(since)));
            }
        }
        let delta_resp = apply_mirror_auth(
            client.get(format!("{remote_url}/api/v2/sync/catalog-delta?{qs}")),
            &auth,
        )
        .send()
        .await
        .map_err(|e| ApiError::internal(format!("拉取远端 catalog-delta 失败: {e}")))?;

        if !delta_resp.status().is_success() {
            let code = delta_resp.status().as_u16();
            let text = delta_resp.text().await.unwrap_or_default();
            return Err(ApiError::internal(format!(
                "GET /api/v2/sync/catalog-delta failed (HTTP {code}): {text}"
            )));
        }

        let delta: CatalogDeltaSummary = delta_resp
            .json()
            .await
            .map_err(|e| ApiError::internal(format!("解析远端 catalog-delta JSON 失败: {e}")))?;

        new_delta_cursor = Some(delta.generated_at.clone());
        let remote_node_id = delta.server_node_id.clone();
        let remote_node_name = delta.server_node_name.clone();
        let preview_glbs = delta.preview_glbs.clone();
        let part_slots = delta.part_slots.clone();
        if !delta.skill_manifest.is_empty() || remote_skill_manifest_opt.is_none() {
            remote_skill_manifest_opt = Some(delta.skill_manifest.clone());
        }

        let st_upsert = Arc::clone(&state);
        let (upserted_count, thumb_paths) = run_blocking(move || {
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
                // Resolve ancestor hierarchy from delta first, falling back to existing local variant metadata
                // so incremental deltas never drop commits or misfile them under "未分类".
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
                let resolved_asset_kind = remote_asset_opt.map(|a| a.kind.clone());

                // Preserve remote incomplete placeholder/uploading commits instead of turning them into remote_stub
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

            // Apply authoritative refs from Primary NAS AFTER upserting all commits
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
                // Legacy server fallback: advance branch refs in chronological order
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

            Ok((stubs_written, thumbs))
        })
        .await?;
        pulled_commits = upserted_count;

        // Non-fatal: pull GLB preview sidecars
        if cfg.sync_glb_previews && !preview_glbs.is_empty() {
            pull_preview_glbs_nonfatal(
                &state,
                &client,
                &remote_url,
                &auth,
                preview_glbs,
            )
            .await;
        }
        // Non-fatal: warm thumbnail refs count (thumbnails served by vault HTTP /api/raw)
        let _ = thumb_paths;

        // Non-fatal: pull remote skills into local Skill Hub with 3-way conflict protection
        if include_skills {
            let remote_manifest_for_pull = match remote_skill_manifest_opt.take() {
                Some(m) if !m.is_empty() => m,
                _ => fetch_remote_skill_manifest(&client, &remote_url, &auth, &mut logs)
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
                    remote_manifest_for_pull,
                    !do_push,
                    &mut skill_baselines,
                    &mut logs,
                )
                .await;
                pulled_skills = cnt;
                if changed {
                    baselines_changed = true;
                }
            }
        }

        // Hydrate pinned commits if requested (never attempts to hydrate incomplete remote placeholders)
        if hydrate_pinned {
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

    let summary_msg = format!(
        "同步完成 (direction={dir}): 推送 {pushed_commits} 提交 / {pushed_skills} 技能，拉取 {pulled_commits} 提交 / {pulled_skills} 技能，自动 Hydrate {hydrated_commits} 项"
    );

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
        if baselines_changed {
            let mut latest_prefs = load_mirror_prefs(&engine);
            latest_prefs
                .synced_skill_baselines
                .insert(remote_key, skill_baselines);
            save_mirror_prefs(&engine, &latest_prefs);
        }
        Ok(())
    })
    .await?;

    Ok(serde_json::json!({
        "ok": true,
        "direction": dir,
        "pushedCommits": pushed_commits,
        "pulledCommits": pulled_commits,
        "hydratedCommits": hydrated_commits,
        "pushedSkills": pushed_skills,
        "pulledSkills": pulled_skills,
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

async fn fetch_remote_skill_manifest(
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    logs: &mut Vec<(String, String)>,
) -> Option<Vec<vault_core::SkillManifestEntry>> {
    match apply_mirror_auth(
        client.get(format!("{remote_url}/api/v2/skills/manifest")),
        auth,
    )
    .send()
    .await
    {
        Ok(r) if r.status().is_success() => r
            .json::<vault_core::SkillManifestResponse>()
            .await
            .ok()
            .map(|m| m.skills),
        Ok(r) => {
            let code = r.status().as_u16();
            if !matches!(code, 404 | 405 | 501) {
                logs.push((
                    "warn".to_string(),
                    format!("获取远端技能清单返回 HTTP {code}"),
                ));
            }
            None
        }
        Err(e) => {
            logs.push(("warn".to_string(), format!("获取远端技能清单失败: {e}")));
            None
        }
    }
}

async fn sync_push_skills_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    node_name: &str,
    remote_manifest: &[vault_core::SkillManifestEntry],
    baselines: &mut HashMap<String, SyncedSkillBaseline>,
    logs: &mut Vec<(String, String)>,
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

        match apply_mirror_auth(
            client
                .post(format!("{remote_url}/api/v2/skills/sync/push"))
                .json(&serde_json::json!({
                    "sourceNode": node_name,
                    "force": false,
                    "skills": [skill_item],
                })),
            auth,
        )
        .send()
        .await
        {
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

#[allow(clippy::too_many_arguments)]
async fn sync_pull_skills_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    node_name: &str,
    remote_manifest: Vec<vault_core::SkillManifestEntry>,
    pull_only_mode: bool,
    baselines: &mut HashMap<String, SyncedSkillBaseline>,
    logs: &mut Vec<(String, String)>,
) -> (u64, bool) {
    let st_local = Arc::clone(state);
    let local_hashes: HashMap<String, String> = run_blocking(move || {
        let engine = st_local.lock_engine()?;
        let m = engine.get_skills_manifest(None)?;
        Ok(m.skills
            .into_iter()
            .map(|s| (s.slug, s.content_hash))
            .collect())
    })
    .await
    .unwrap_or_default();

    let mut pulled: u64 = 0;
    let mut baselines_changed = false;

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

        let mut files: Vec<SkillFileInput> = Vec::new();
        let mut failed = false;
        for f in &entry.files {
            let qpath = urlencoded(&f.rel_path);
            let resp = match apply_mirror_auth(
                client.get(format!("{remote_url}/api/v2/skills/{}/file?path={qpath}", entry.slug)),
                auth,
            )
            .send()
            .await
            {
                Ok(r) if r.status().is_success() => r,
                _ => {
                    failed = true;
                    break;
                }
            };
            let Ok(bytes) = resp.bytes().await else {
                failed = true;
                break;
            };
            files.push(SkillFileInput {
                rel_path: f.rel_path.clone(),
                blake3_hash: None,
                raw_size: Some(bytes.len() as u64),
                content_text: if f.is_text {
                    String::from_utf8(bytes.to_vec()).ok()
                } else {
                    None
                },
                content_bytes: if f.is_text { None } else { Some(bytes.to_vec()) },
                mime_type: Some(f.mime_type.clone()),
                is_text: Some(f.is_text),
                is_executable: f.is_executable,
            });
        }
        if failed || files.is_empty() {
            continue;
        }
        let st_put = Arc::clone(state);
        let slug = entry.slug.clone();
        let scope = entry.scope.clone();
        let nn = node_name.to_string();
        match run_blocking(move || {
            let engine = st_put.lock_engine()?;
            let _ = engine.upsert_skill_revision(UpsertSkillRevisionInput {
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
            Ok(())
        })
        .await
        {
            Ok(()) => {
                pulled += 1;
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
    (pulled, baselines_changed)
}

async fn pull_preview_glbs_nonfatal(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    preview_glbs: Vec<vault_core::BlobPreviewGlbRecord>,
) {
    let cas = match state.cas_snapshot() {
        Ok(c) => c,
        Err(_) => return,
    };
    for p in preview_glbs {
        let glb_hash = p.glb_blake3_hash.trim().to_ascii_lowercase();
        if glb_hash.is_empty() {
            continue;
        }
        if cas.locate_existing_blob(&glb_hash).ok().flatten().is_none() {
            let Ok(resp) = apply_mirror_auth(
                client.get(format!("{remote_url}/api/blobs/{glb_hash}")),
                auth,
            )
            .send()
            .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(bytes) = resp.bytes().await else {
                continue;
            };
            let st_put = Arc::clone(state);
            let h_put = glb_hash.clone();
            let _ = run_blocking(move || {
                let _ = st_put.put_verified_blob(&h_put, &bytes)?;
                Ok(())
            })
            .await;
        }
        let st_rec = Arc::clone(state);
        let _ = run_blocking(move || {
            let _ = st_rec.record_synced_blob_preview_glb(
                &p.source_blake3_hash,
                &glb_hash,
                p.vertex_count,
                p.face_count,
                p.file_size,
                &p.generator,
            );
            Ok(())
        })
        .await;
    }
}

pub async fn hydrate_commit_from_remote(
    state: &Arc<AppState>,
    commit_id: &str,
) -> Result<serde_json::Value, ApiError> {
    // Per-commit singleflight lock prevents concurrent auto-hydrate / manual hydrate races
    let commit_lock = state.mirror_runtime.commit_hydrate_lock(commit_id);
    let _commit_guard = commit_lock.lock().await;

    let st_cfg = Arc::clone(state);
    let (cfg, auth) = run_blocking(move || {
        let extra = st_cfg.get_settings().ok().map(|s| s.extra);
        let engine = st_cfg.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        let prefs = load_mirror_prefs(&engine);
        let auth = resolve_mirror_auth_headers(&cfg, &prefs, extra.as_ref());
        Ok((cfg, auth))
    })
    .await?;

    let res = hydrate_single_commit_from_remote_with_auth(state, &cfg.remote_url, &auth, commit_id).await?;
    serde_json::to_value(res).map_err(|e| ApiError::internal(e.to_string()))
}

async fn handle_hydrate_commit(
    State(state): State<Arc<AppState>>,
    Path(commit_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(hydrate_commit_from_remote(&state, &commit_id).await?))
}

async fn handle_evict_cache(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MirrorEvictRequest>,
) -> Result<Json<MirrorEvictResponse>, ApiError> {
    let res = run_blocking(move || {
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

        let candidates = engine.list_evictable_blobs_lru(
            &cfg.node_id,
            &effective_pinned_assets,
            &effective_pinned_branches,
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
            if protected_skill_blobs.contains(&hash) || protected_pending_blobs.contains(&hash) {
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
    .await?;
    Ok(Json(res))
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
