use crate::api_types::{
    BlobCheckRequest, ChunkCheckRequest, CommitVerifyV2Request, CompareVersionsRequest,
    CreateCommitV2HttpRequest,
    CreateRefV2Request, CreateVersionHttpRequest, DeleteVersionsV2HttpRequest,
    ExportReleaseHttpRequest, GcV2HttpRequest, GenerateCommitPreviewGlbRequest,
    GenerateThumbnailsRequest, LaunchExternalRequest, MarkShadowSyncedRequest,
    MergePreviewV2Request, RestoreVersionHttpRequest, ScanWorkspaceRequest, SetReleaseHttpRequest,
    StorageEstimateHttpRequest, SyncCompositionsRequest, SyncPullRequest, SyncPushRequest,
    SyncTestRequest, UpdatePartSlotsRequest, UpdateVariantHttpRequest,
    VerifyCommitAssemblyRequest,
};
use crate::auth_http::{
    handle_auth_change_password, handle_auth_login, handle_auth_logout,
    handle_auth_revoke_api_token, handle_auth_revoke_other_sessions, handle_auth_rotate_api_token,
    handle_auth_setup, handle_auth_status, vault_auth_middleware,
};
use crate::image_meta::{content_type_for_path, sniff_content_type};
use crate::service::{ApiError, AppState};
use crate::sync_client;
use crate::v2_airef::ResolveAiRefRequest;
use crate::v2_assemblies::{
    BuildAssemblyRequest, CreateAdaptationRequest, ResolveAssemblyRequest, SaveAssemblyRequest,
};
use crate::v2_branch_compose::{
    ExecuteBranchSyncRequest, PreviewBranchSyncRequest, PropagateBranchSyncRequest,
};
use crate::v2_downloads::{
    build_content_disposition, parse_http_byte_range, DownloadPlanRequest,
    ExecuteDownloadRequest, ExecuteRestoreV2Request, ParsedRange, RestorePlanRequest,
};
use crate::v2_m4l::CompatibilityPreviewRequest;
use crate::v2_media::{PreviewAudioPairingsRequest, SaveMediaTracksRequest};
use crate::v2_parts::{ExtractPartRequest, IndexPartsRequest, SearchPartsQuery};
use crate::v2_preview3d::Preview3dQuery;
use crate::v2_references::{
    CreateReferenceRequest, CreateReferenceVersionRequest, ListReferencesQuery,
    RestoreReferenceVersionRequest, UpdateReferenceRequest, UpdateReferenceTypeLabelsRequest,
    UpdateReferenceVersionRequest, UploadReferenceImageQuery,
};
use crate::v2_streaming::body_from_blocking_reader;
use crate::v2_workspace_service::{
    drain_outbox_to_remote, probe_remote_verification_context, probe_workspace_remote_contexts,
    ApplyShelfHttpRequest, BindOrFetchWorkspaceHttpRequest, CreateShelfHttpRequest,
    OutboxSyncHttpRequest, SyncFinalizeRequest, SyncPrepareRequest, WorkspaceActionPlanHttpRequest,
    WorkspaceApplyHttpRequest, WorkspaceSubmitHttpRequest,
};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use futures_core::Stream;
use serde::Deserialize;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::compression::predicate::{DefaultPredicate, Predicate};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use vault_core::{AppSettings, MergeCommitInput, SyncReceiveVersionPayload};

/// Skips gzip compression for already-compressed or binary streaming MIME types while
/// allowing JS/CSS/HTML/JSON/WASM to be compressed via `DefaultPredicate`.
#[derive(Clone, Default)]
struct VaultCompressionPredicate {
    inner: DefaultPredicate,
}

impl Predicate for VaultCompressionPredicate {
    fn should_compress<B: axum::body::HttpBody>(&self, response: &axum::http::Response<B>) -> bool {
        if let Some(ct) = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
        {
            let mime = ct.split(';').next().unwrap_or(ct).trim().to_ascii_lowercase();
            if mime.starts_with("video/")
                || mime.starts_with("audio/")
                || matches!(
                    mime.as_str(),
                    "text/event-stream"
                        | "application/octet-stream"
                        | "application/zip"
                        | "application/zstd"
                        | "application/x-zstd"
                        | "application/gzip"
                        | "model/gltf-binary"
                )
            {
                return false;
            }
        }
        self.inner.should_compress(response)
    }
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub const DEFAULT_API_HOST: &str = "127.0.0.1";
pub const DEFAULT_API_PORT: u16 = 17420;

#[derive(Debug, Deserialize)]
struct RawFileQuery {
    path: String,
}

#[derive(Debug, Default, Deserialize)]
struct DeleteVariantQuery {
    #[serde(default)]
    force: bool,
}

#[derive(Debug, Default, Deserialize)]
struct JobsListQuery {
    limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct ThumbnailSlotQuery {
    slot: Option<u8>,
}

fn extract_codec_headers(headers: &HeaderMap) -> Result<(Option<String>, Option<u64>), ApiError> {
    let codec = headers
        .get("x-vault-codec")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let raw_size = match headers.get("x-vault-raw-size").and_then(|v| v.to_str().ok()) {
        Some(raw) if !raw.trim().is_empty() => {
            let parsed = raw.trim().parse::<u64>().map_err(|_| {
                ApiError::bad_request(format!("Invalid X-Vault-Raw-Size header: '{raw}'"))
            })?;
            Some(parsed)
        }
        _ => None,
    };
    Ok((codec, raw_size))
}

async fn run_blocking<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(format!("Worker task join error: {e}")))?
}

pub fn parse_bind_socket_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let clean = host.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = clean.parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    format!("{host}:{port}")
        .parse::<SocketAddr>()
        .map_err(|e| format!("Invalid bind address {host}:{port}: {e}"))
}

pub fn build_router(state: Arc<AppState>, static_dir: Option<PathBuf>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers(Any)
        .expose_headers([
            axum::http::HeaderName::from_static("mcp-session-id"),
            header::ETAG,
            axum::http::HeaderName::from_static("x-skill-revision-no"),
            header::CONTENT_DISPOSITION,
            header::CONTENT_LENGTH,
        ]);

    // Blob / chunk / thumbnail upload routes allow arbitrarily large payloads
    let blob_routes = Router::new()
        .route("/api/blobs/:hash", get(handle_blob_raw).put(handle_put_blob))
        .route(
            "/api/v2/chunks/:hash",
            get(handle_v2_get_chunk).put(handle_v2_put_chunk),
        )
        .route(
            "/api/variants/:id/thumbnail",
            put(handle_upload_variant_thumbnail).delete(handle_delete_variant_thumbnail),
        )
        .route(
            "/api/v2/references/:id/images",
            post(handle_v2_upload_reference_image),
        )
        .route(
            "/api/v2/previews/glb/:source_hash",
            get(handle_v2_get_preview_glb).put(handle_v2_put_preview_glb),
        )
        .merge(crate::v2_nettest::nettest_upload_routes())
        .merge(crate::v2_mirror::remote_proxy_routes())
        .layer(DefaultBodyLimit::disable());

    let api = Router::new()
        .route("/api/health", get(handle_health))
        // Web Login, First-Time Admin Setup, Session Cookies & API Token Management
        .route("/api/auth/status", get(handle_auth_status))
        .route("/api/auth/setup", post(handle_auth_setup))
        .route("/api/auth/login", post(handle_auth_login))
        .route("/api/auth/logout", post(handle_auth_logout))
        .route("/api/auth/password", post(handle_auth_change_password))
        .route(
            "/api/auth/api-token/rotate",
            post(handle_auth_rotate_api_token),
        )
        .route("/api/auth/api-token", delete(handle_auth_revoke_api_token))
        .route(
            "/api/auth/sessions/revoke-others",
            post(handle_auth_revoke_other_sessions),
        )
        .route("/api/library", get(handle_get_library))
        .route("/api/scan", post(handle_scan_workspace))
        .route("/api/variants/prune-empty", post(handle_prune_empty_variants))
        .route(
            "/api/variants/:id",
            get(handle_get_variant_detail)
                .patch(handle_update_variant)
                .delete(handle_delete_variant),
        )
        .route("/api/variants/:id/versions", post(handle_create_version))
        .route(
            "/api/variants/:id/import-savepoints",
            post(handle_import_savepoints),
        )
        .route("/api/versions/compare", post(handle_compare_versions))
        .route("/api/versions/:id", get(handle_get_version_bundle))
        .route("/api/versions/:id/restore", post(handle_restore_version))
        .route("/api/versions/:id/release", patch(handle_set_release))
        .route("/api/versions/:id/textures", get(handle_get_textures))
        .route("/api/versions/:id/export", post(handle_export_release))
        .route("/api/launch", post(handle_launch))
        .route("/api/settings", get(handle_get_settings).put(handle_put_settings))
        .route("/api/vault/verify", post(handle_verify_vault))
        .route("/api/thumbnails/generate", post(handle_generate_thumbnails))
        .route("/api/files/raw", get(handle_raw_file))
        // NAS Git-style Deduplicated Sync Endpoints
        .route("/api/blobs/check", post(handle_check_blobs))
        .route("/api/sync/receive-version", post(handle_receive_version))
        .route("/api/sync/test", post(handle_sync_test))
        .route("/api/sync/push", post(handle_sync_push))
        .route("/api/sync/push-async", post(handle_sync_push_async))
        .route("/api/sync/pull", post(handle_sync_pull))
        // M1 / M2 v2 Endpoints (Assets, Explicit Refs, Multi-Parent DAG, Merge, Offline Downloads, Safe Restore)
        .route("/api/v2/capabilities", get(handle_v2_capabilities))
        .route("/api/v2/assets", get(handle_v2_list_assets))
        .route("/api/v2/assets/:id", get(handle_v2_get_asset))
        .route("/api/v2/assets/:id/graph", get(handle_v2_asset_graph))
        .route("/api/v2/assets/:id/refs", post(handle_v2_create_ref))
        .route(
            "/api/v2/assets/:id/refs/:kind/*name",
            delete(handle_v2_delete_ref),
        )
        .route("/api/v2/assets/:id/commits", post(handle_v2_create_commit))
        .route(
            "/api/v2/assets/:id/versions/delete",
            post(handle_v2_delete_versions),
        )
        .route(
            "/api/v2/refs/resolve",
            get(handle_v2_resolve_ai_ref_get).post(handle_v2_resolve_ai_ref_post),
        )
        .route("/api/v2/merges/preview", post(handle_v2_merge_preview))
        .route("/api/v2/merges/commit", post(handle_v2_merge_commit))
        .route("/api/v2/commits/:id/manifest", get(handle_v2_commit_manifest))
        .route("/api/v2/commits/:id/verify", post(handle_v2_verify_commit))
        .route(
            "/api/v2/commits/:id/verify-assembly",
            post(handle_v2_verify_commit_assembly),
        )
        .route(
            "/api/v2/commits/:id/files/:file_id/content",
            get(handle_v2_commit_file_content),
        )
        .route("/api/v2/downloads/plan", post(handle_v2_download_plan))
        .route("/api/v2/downloads", post(handle_v2_execute_download))
        .route(
            "/api/v2/downloads/:id/content",
            get(handle_v2_download_content),
        )
        .route("/api/v2/restores/plan", post(handle_v2_restore_plan))
        .route("/api/v2/restores", post(handle_v2_execute_restore))
        // M3 / M3G Chunked Sync, Global Dedup Stats & Root-Tracing GC
        .route("/api/v2/chunks/check", post(handle_v2_check_chunks))
        .route("/api/v2/sync/prepare", post(handle_v2_sync_prepare))
        .route("/api/v2/sync/finalize", post(handle_v2_sync_finalize))
        .route(
            "/api/v2/sync/compositions",
            post(handle_v2_sync_post_compositions),
        )
        .route(
            "/api/v2/sync/compositions/:asset_id",
            get(handle_v2_sync_get_compositions),
        )
        .route("/api/v2/storage/stats", get(handle_v2_storage_stats))
        .route("/api/v2/storage/estimate", post(handle_v2_storage_estimate))
        .route("/api/v2/vault/gc", post(handle_v2_gc))
        // M2W Personal P4-Style Workspace Routes
        .route(
            "/api/v2/workspaces",
            get(handle_v2_list_workspaces).post(handle_v2_bind_or_fetch_workspace),
        )
        .route("/api/v2/workspaces/:id/status", get(handle_v2_workspace_status))
        .route(
            "/api/v2/workspaces/:id/refresh",
            post(handle_v2_workspace_refresh),
        )
        .route("/api/v2/workspaces/:id/plan", post(handle_v2_workspace_plan))
        .route("/api/v2/workspaces/:id/apply", post(handle_v2_workspace_apply))
        .route(
            "/api/v2/workspaces/:id/submit",
            post(handle_v2_workspace_submit),
        )
        .route(
            "/api/v2/workspaces/:id/outbox/sync",
            post(handle_v2_workspace_outbox_sync),
        )
        .route(
            "/api/v2/workspaces/:id/shelves",
            get(handle_v2_list_shelves).post(handle_v2_create_shelf),
        )
        .route(
            "/api/v2/workspaces/:id/shelves/:sid/apply",
            post(handle_v2_apply_shelf),
        )
        .route(
            "/api/v2/workspaces/:id/shelves/:sid",
            delete(handle_v2_delete_shelf),
        )
        // M4L Read-Only Analysis & PMX+VMD Compatibility
        .route(
            "/api/v2/commits/:id/files/:file_id/analysis",
            get(handle_v2_file_analysis),
        )
        .route(
            "/api/v2/compatibility/preview",
            post(handle_v2_compatibility_preview),
        )
        // Wave 3: M4 Parts Wardrobe Index, Slot Registry, Bindings & L2 Extraction
        .route(
            "/api/v2/parts/slots",
            get(handle_v2_get_part_slots).put(handle_v2_save_part_slots),
        )
        .route("/api/v2/parts/index", post(handle_v2_index_parts))
        .route("/api/v2/parts", get(handle_v2_search_parts))
        .route("/api/v2/parts/:id/binding", patch(handle_v2_update_part_binding))
        .route("/api/v2/parts/:id/extract", post(handle_v2_extract_part))
        // Wave 3: M5 Motion, Audio & Performance Studio
        .route(
            "/api/v2/media/:id/tracks",
            get(handle_v2_get_media_tracks).post(handle_v2_save_media_tracks),
        )
        .route(
            "/api/v2/media/pairings/preview",
            post(handle_v2_preview_audio_pairings),
        )
        .route(
            "/api/v2/commits/:id/files/:file_id/audio-info",
            get(handle_v2_get_audio_info),
        )
        // Wave 3: M6 Interactive 3D Preview & Dual-Viewport Diff
        .route(
            "/api/v2/commits/:id/preview-3d",
            get(handle_v2_get_preview_3d),
        )
        .route(
            "/api/v2/commits/:id/preview-sources",
            get(handle_v2_get_commit_preview_sources),
        )
        .route(
            "/api/v2/commits/:id/preview-glb",
            post(handle_v2_generate_commit_preview_glb),
        )
        // Wave 3: M7 + M8 + M9 Outfits, Verified L3 Assembly, Adaptations & Jobs
        .route("/api/v2/assemblies", get(handle_v2_list_saved_assemblies))
        .route("/api/v2/assemblies/resolve", post(handle_v2_resolve_assembly))
        .route("/api/v2/assemblies/save", post(handle_v2_save_assembly))
        .route("/api/v2/assemblies/build", post(handle_v2_build_assembly))
        // Parts-Driven Composable Branches & Auto-Propagation (slash-safe routes)
        .route(
            "/api/v2/assets/:id/branch-compositions",
            get(handle_v2_list_branch_compositions).put(handle_v2_upsert_branch_composition),
        )
        .route(
            "/api/v2/assets/:id/branch-compositions/:comp_id",
            delete(handle_v2_delete_branch_composition),
        )
        .route(
            "/api/v2/branch-compositions/:comp_id/preview-sync",
            post(handle_v2_preview_branch_sync),
        )
        .route(
            "/api/v2/branch-compositions/:comp_id/sync",
            post(handle_v2_execute_branch_sync),
        )
        .route(
            "/api/v2/branch-compositions/:comp_id/mark-synced",
            post(handle_v2_mark_shadow_synced),
        )
        .route(
            "/api/v2/assets/:id/propagate-sync",
            post(handle_v2_propagate_branch_sync),
        )
        .route("/api/v2/adaptations", post(handle_v2_create_adaptation))
        .route("/api/v2/jobs", get(handle_v2_list_jobs))
        .route("/api/v2/jobs/:id", get(handle_v2_get_job))
        .route("/api/v2/jobs/:id/cancel", post(handle_v2_cancel_job))
        .route("/api/v2/transfers/live", get(handle_v2_live_transfers))
        // Custom Library Groups / Categories & Asset Types (#108)
        .route(
            "/api/v2/categories",
            get(handle_v2_list_categories).post(handle_v2_create_category),
        )
        .route(
            "/api/v2/categories/batch-assign",
            post(handle_v2_batch_assign_category),
        )
        .route(
            "/api/v2/categories/:id",
            patch(handle_v2_update_category).delete(handle_v2_delete_category),
        )
        .route(
            "/api/v2/assets/:id/categories",
            put(handle_v2_set_asset_categories),
        )
        // Reference Image / Concept & 3-View Library (#202, #233)
        .route(
            "/api/v2/references",
            get(handle_v2_list_references).post(handle_v2_create_reference),
        )
        .route(
            "/api/v2/references/type-labels",
            get(handle_v2_get_reference_type_labels).put(handle_v2_update_reference_type_labels),
        )
        .route(
            "/api/v2/references/:id",
            patch(handle_v2_update_reference).delete(handle_v2_delete_reference),
        )
        .route(
            "/api/v2/references/:id/images/:file_id",
            delete(handle_v2_delete_reference_image),
        )
        .route(
            "/api/v2/references/:id/versions",
            get(handle_v2_list_reference_versions).post(handle_v2_create_reference_version),
        )
        .route(
            "/api/v2/references/:id/versions/:version_id",
            get(handle_v2_get_reference_version).patch(handle_v2_update_reference_version),
        )
        .route(
            "/api/v2/references/:id/versions/:version_id/restore",
            post(handle_v2_restore_reference_version),
        )
        .merge(blob_routes)
        .merge(crate::v2_skills::skill_routes())
        .merge(crate::v2_tools::tool_routes())
        .merge(crate::mcp_http::mcp_routes())
        .merge(crate::v2_mirror::mirror_routes())
        .merge(crate::v2_releases::release_routes())
        .merge(crate::v2_nettest::nettest_routes())
        .merge(crate::desktop_updater::desktop_update_routes())
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            vault_auth_middleware,
        ))
        .with_state(state)
        .layer(cors);

    let compression = CompressionLayer::new().compress_when(VaultCompressionPredicate::default());

    if let Some(dir) = static_dir {
        if dir.is_dir() {
            let index = dir.join("index.html");
            let serve_dir = ServeDir::new(&dir).not_found_service(ServeFile::new(index));
            return api.fallback_service(serve_dir).layer(compression);
        }
    }

    api.layer(compression)
}

pub async fn serve_http_api(
    state: Arc<AppState>,
    host: &str,
    port: u16,
    static_dir: Option<PathBuf>,
) -> Result<(), String> {
    let addr = parse_bind_socket_addr(host, port)?;

    let mirror_state = Arc::clone(&state);
    let router = build_router(state, static_dir);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("Failed to bind HTTP API on {addr}: {e}"))?;

    crate::v2_mirror::spawn_edge_mirror_scheduler(mirror_state);
    tracing::info!("Model Manager HTTP API listening on http://{addr}");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .map_err(|e| format!("HTTP server error: {e}"))
}

async fn maybe_auto_hydrate_remote_stub(
    state: &Arc<AppState>,
    err: &ApiError,
) -> Result<bool, ApiError> {
    if err.error_code != Some("REMOTE_STUB_NOT_HYDRATED") {
        return Ok(false);
    }
    let Some(commit_id) = err
        .extra
        .as_ref()
        .and_then(|m| m.get("commitId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
    else {
        return Ok(false);
    };

    let st_cfg = Arc::clone(state);
    let should_hydrate = run_blocking(move || {
        let engine = st_cfg.lock_engine()?;
        let cfg = engine.get_edge_mirror_config()?;
        Ok(cfg.auto_hydrate_on_demand && !cfg.remote_url.trim().is_empty())
    })
    .await?;

    if !should_hydrate {
        return Ok(false);
    }

    let _ = crate::v2_mirror::hydrate_commit_from_remote(state, &commit_id).await?;
    Ok(true)
}

async fn handle_health(State(state): State<Arc<AppState>>) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.health()).await?;
    Ok(Json(res))
}

async fn handle_v2_live_transfers(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || Ok(state.live_transfer_status())).await?;
    Ok(Json(res))
}

async fn handle_get_library(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_library_tree()).await?;
    Ok(Json(res))
}

async fn handle_scan_workspace(
    State(state): State<Arc<AppState>>,
    body: Option<Json<ScanWorkspaceRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.scan_workspace(req)).await?;
    Ok(Json(res))
}

async fn handle_get_variant_detail(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_variant_detail(&id)).await?;
    Ok(Json(res))
}

async fn handle_create_version(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<CreateVersionHttpRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.create_version(&id, req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_get_version_bundle(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_version_bundle(&id)).await?;
    Ok(Json(res))
}

async fn handle_restore_version(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<RestoreVersionHttpRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.restore_version(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_set_release(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SetReleaseHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.set_version_release(&id, req.is_release)).await?;
    Ok(Json(res))
}

async fn handle_compare_versions(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CompareVersionsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.compare_versions(req)).await?;
    Ok(Json(res))
}

async fn handle_get_textures(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_version_textures(&id)).await?;
    Ok(Json(res))
}

async fn handle_import_savepoints(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.import_savepoints(&id)).await?;
    Ok(Json(res))
}

async fn handle_launch(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LaunchExternalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.launch_external_app(req)).await?;
    Ok(Json(res))
}

async fn handle_export_release(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<ExportReleaseHttpRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.export_release_package(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_get_settings(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_settings()).await?;
    Ok(Json(res))
}

async fn handle_put_settings(
    State(state): State<Arc<AppState>>,
    Json(settings): Json<AppSettings>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.update_settings(settings)).await?;
    Ok(Json(res))
}

async fn handle_verify_vault(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.verify_vault()).await?;
    Ok(Json(res))
}

async fn handle_generate_thumbnails(
    State(state): State<Arc<AppState>>,
    body: Option<Json<GenerateThumbnailsRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.generate_thumbnails(req)).await?;
    Ok(Json(res))
}

async fn handle_raw_file(
    State(state): State<Arc<AppState>>,
    Query(query): Query<RawFileQuery>,
) -> Result<Response, ApiError> {
    let (file, file_len, mime) = run_blocking(move || {
        let (path, len, ext_mime) = state.resolve_raw_file_path(&query.path)?;
        let mut f = std::fs::File::open(&path).map_err(|e| ApiError::internal(e.to_string()))?;
        let mime = if ext_mime == "application/octet-stream" && len > 0 {
            let mut head = [0u8; 32];
            let n = f
                .read(&mut head[..(len.min(32) as usize)])
                .map_err(|e| ApiError::internal(e.to_string()))?;
            f.seek(SeekFrom::Start(0))
                .map_err(|e| ApiError::internal(e.to_string()))?;
            sniff_content_type(&head[..n])
        } else {
            ext_mime
        };
        Ok((f, len, mime))
    })
    .await?;
    let body = body_from_blocking_reader(file);
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
            (
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&file_len.to_string())
                    .unwrap_or_else(|_| HeaderValue::from_static("0")),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            ),
        ],
        body,
    )
        .into_response())
}

async fn handle_blob_raw(
    State(state): State<Arc<AppState>>,
    AxumPath(hash): AxumPath<String>,
) -> Result<Response, ApiError> {
    let hash_lower = hash.trim().to_ascii_lowercase();
    let etag = format!("\"{hash_lower}\"");
    let open_blob = |st: Arc<AppState>, h: String| async move {
        run_blocking(move || {
            let handle = st.open_blob_handle(&h)?;
            let mime = if handle.raw_size > 0 {
                let end = (handle.raw_size - 1).min(31);
                handle
                    .read_range(0, end)
                    .map(|head| sniff_content_type(&head))
                    .unwrap_or("application/octet-stream")
            } else {
                "application/octet-stream"
            };
            let total = handle.raw_size;
            let reader = handle.open_stream_reader().map_err(ApiError::from)?;
            Ok((reader, total, mime))
        })
        .await
    };

    let (reader, total_len, mime) = match open_blob(Arc::clone(&state), hash_lower.clone()).await {
        Ok(res) => res,
        Err(err) => {
            if maybe_auto_hydrate_remote_stub(&state, &err).await? {
                open_blob(Arc::clone(&state), hash_lower.clone()).await?
            } else {
                return Err(err);
            }
        }
    };
    let body = body_from_blocking_reader(crate::transfer_telemetry::CountingDownloadReader::new(
        reader,
        Arc::clone(&state.transfers),
    ));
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
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            ),
        ],
        body,
    )
        .into_response())
}

async fn handle_check_blobs(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BlobCheckRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.check_blobs(req)).await?;
    Ok(Json(res))
}

async fn handle_put_blob(
    State(state): State<Arc<AppState>>,
    AxumPath(hash): AxumPath<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, ApiError> {
    let (codec, expected_raw_size) = extract_codec_headers(&headers)?;
    let precompressed_zstd = match codec.as_deref().map(|c| c.trim().to_ascii_lowercase()).as_deref()
    {
        Some("zstd") => true,
        Some("") | Some("none") | Some("raw") | None => false,
        Some(other) => {
            return Err(ApiError::bad_request(format!(
                "Unsupported X-Vault-Codec '{other}' (expected 'zstd' or 'none')"
            )));
        }
    };

    // Stream request body frames to a temp file inside `cas.staging_dir()` via a bounded
    // channel (~1 MiB peak RAM even for multi-GB uploads!) and clean up automatically on drop.
    let staging_dir = {
        let s = Arc::clone(&state);
        run_blocking(move || Ok(s.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(".tmp-upload-blob-{}.part", uuid::Uuid::new_v4()));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Bytes>(4);
    let writer_path = tmp_path.clone();
    let writer_guard = Arc::clone(&tmp_guard);
    let writer_task = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let _guard = writer_guard;
        if let Some(parent) = writer_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
        }
        let file = std::fs::File::create(&writer_path)
            .map_err(|e| ApiError::internal(format!("Create upload temp file failed: {e}")))?;
        let mut writer = std::io::BufWriter::with_capacity(128 * 1024, file);
        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| ApiError::internal(format!("Write upload temp file failed: {e}")))?;
        }
        writer
            .flush()
            .map_err(|e| ApiError::internal(format!("Flush upload temp file failed: {e}")))?;
        Ok(())
    });

    let mut stream = std::pin::pin!(body.into_data_stream());
    let mut stream_err: Option<ApiError> = None;
    while let Some(next) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match next {
            Ok(chunk) => {
                if !chunk.is_empty() {
                    state.transfers.record_upload_bytes(chunk.len() as u64);
                    if tx.send(chunk).await.is_err() {
                        break;
                    }
                }
            }
            Err(err) => {
                stream_err = Some(ApiError::bad_request(format!(
                    "Upload body stream error: {err}"
                )));
                break;
            }
        }
    }
    drop(tx);
    let writer_res = writer_task
        .await
        .map_err(|e| ApiError::internal(format!("Upload writer task join error: {e}")))?;
    if let Some(err) = stream_err {
        return Err(err);
    }
    writer_res?;

    let res = run_blocking(move || {
        state.put_verified_blob_file_with_codec(
            &hash,
            &tmp_path,
            precompressed_zstd,
            expected_raw_size,
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_receive_version(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<SyncReceiveVersionPayload>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.receive_synced_version(payload)).await?;
    Ok(Json(res))
}

async fn handle_sync_test(
    State(state): State<Arc<AppState>>,
    body: Option<Json<SyncTestRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = sync_client::test_nas_connection(state, req).await?;
    Ok(Json(res))
}

async fn handle_sync_push(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SyncPushRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = sync_client::push_version_to_nas(state, req).await?;
    Ok(Json(res))
}

async fn handle_sync_push_async(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SyncPushRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = sync_client::start_push_version_to_nas_async(state, req).await?;
    Ok((StatusCode::ACCEPTED, Json(res)))
}

async fn handle_sync_pull(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SyncPullRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = sync_client::pull_version_from_nas(state, req).await?;
    Ok(Json(res))
}

async fn handle_update_variant(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateVariantHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.update_variant(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_upload_variant_thumbnail(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ThumbnailSlotQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let slot = query.slot.unwrap_or(0);
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let res = run_blocking(move || {
        state.upload_variant_thumbnail(&id, &body, content_type.as_deref(), slot)
    })
    .await?;
    Ok(Json(res))
}

async fn handle_delete_variant_thumbnail(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ThumbnailSlotQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let slot = query.slot.unwrap_or(1);
    let res = run_blocking(move || state.delete_variant_thumbnail(&id, slot)).await?;
    Ok(Json(res))
}

async fn handle_delete_variant(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<DeleteVariantQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.delete_variant(&id, query.force)).await?;
    Ok(Json(res))
}

async fn handle_prune_empty_variants(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.prune_empty_variants()).await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// M1 / M2 /api/v2 Handlers
// -----------------------------------------------------------------------------

async fn handle_v2_capabilities(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.capabilities_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_list_assets(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_assets_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_get_asset(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_asset_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_asset_graph(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_asset_graph_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_create_ref(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<CreateRefV2Request>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.create_ref_v2(&id, req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_delete_ref(
    State(state): State<Arc<AppState>>,
    AxumPath((id, kind, name)): AxumPath<(String, String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let clean_name = name.trim_start_matches('/').to_string();
    let res = run_blocking(move || state.delete_ref_v2(&id, &kind, &clean_name)).await?;
    Ok(Json(res))
}

async fn handle_v2_create_commit(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<CreateCommitV2HttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.create_commit_v2(&id, req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_delete_versions(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DeleteVersionsV2HttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.delete_versions_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_resolve_ai_ref_get(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ResolveAiRefRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.resolve_ai_ref_v2(&query.raw_ref)).await?;
    Ok(Json(res))
}

async fn handle_v2_resolve_ai_ref_post(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ResolveAiRefRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.resolve_ai_ref_v2(&req.raw_ref)).await?;
    Ok(Json(res))
}

async fn handle_v2_merge_preview(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MergePreviewV2Request>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.preview_merge_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_merge_commit(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MergeCommitInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.commit_merge_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_commit_manifest(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_commit_manifest_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_verify_commit(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<CommitVerifyV2Request>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.verify_commit_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_commit_file_content(
    State(state): State<Arc<AppState>>,
    AxumPath((commit_id, file_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let range_hdr = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let (vf, handle) = {
        let st1 = Arc::clone(&state);
        let c1 = commit_id.clone();
        let f1 = file_id.clone();
        match run_blocking(move || st1.open_commit_file_v2(&c1, &f1)).await {
            Ok(res) => res,
            Err(err) => {
                if maybe_auto_hydrate_remote_stub(&state, &err).await? {
                    let st2 = Arc::clone(&state);
                    run_blocking(move || st2.open_commit_file_v2(&commit_id, &file_id)).await?
                } else {
                    return Err(err);
                }
            }
        }
    };
    let total_len = handle.raw_size;
    let file_name = std::path::Path::new(&vf.rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file.bin".to_string());
    let mime = content_type_for_path(&file_name);
    let etag = format!("\"{}\"", vf.blake3_hash);
    let disposition = build_content_disposition(&file_name);

    let parsed = parse_http_byte_range(range_hdr.as_deref(), total_len);
    match parsed {
        ParsedRange::Unsatisfiable => Ok((
            StatusCode::RANGE_NOT_SATISFIABLE,
            [(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes */{total_len}"))
                    .unwrap_or_else(|_| HeaderValue::from_static("bytes */0")),
            )],
        )
            .into_response()),
        ParsedRange::Partial {
            start,
            end_inclusive,
        } => {
            let part_len = end_inclusive - start + 1;
            let reader = run_blocking(move || {
                handle
                    .open_range_reader(start, end_inclusive)
                    .map_err(ApiError::from)
            })
            .await?;
            let body = body_from_blocking_reader(crate::transfer_telemetry::CountingDownloadReader::new(
        reader,
        Arc::clone(&state.transfers),
    ));
            let content_range = format!("bytes {start}-{end_inclusive}/{total_len}");
            Ok((
                StatusCode::PARTIAL_CONTENT,
                [
                    (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
                    (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
                    (
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&content_range)
                            .unwrap_or_else(|_| HeaderValue::from_static("bytes 0-0/0")),
                    ),
                    (
                        header::CONTENT_LENGTH,
                        HeaderValue::from_str(&part_len.to_string())
                            .unwrap_or_else(|_| HeaderValue::from_static("0")),
                    ),
                    (
                        header::ETAG,
                        HeaderValue::from_str(&etag)
                            .unwrap_or_else(|_| HeaderValue::from_static("\"\"")),
                    ),
                    (
                        header::CONTENT_DISPOSITION,
                        HeaderValue::from_str(&disposition)
                            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
                    ),
                    (
                        header::CACHE_CONTROL,
                        HeaderValue::from_static("public, max-age=31536000, immutable"),
                    ),
                ],
                body,
            )
                .into_response())
        }
        ParsedRange::Full => {
            // Bounded-memory streaming (256 KiB chunks, ~1 MiB peak RAM even for multi-GB files!)
            let reader = run_blocking(move || {
                handle.open_stream_reader().map_err(ApiError::from)
            })
            .await?;
            let body = body_from_blocking_reader(crate::transfer_telemetry::CountingDownloadReader::new(
        reader,
        Arc::clone(&state.transfers),
    ));
            Ok((
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
                    (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
                    (
                        header::CONTENT_LENGTH,
                        HeaderValue::from_str(&total_len.to_string())
                            .unwrap_or_else(|_| HeaderValue::from_static("0")),
                    ),
                    (
                        header::ETAG,
                        HeaderValue::from_str(&etag)
                            .unwrap_or_else(|_| HeaderValue::from_static("\"\"")),
                    ),
                    (
                        header::CONTENT_DISPOSITION,
                        HeaderValue::from_str(&disposition)
                            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
                    ),
                    (
                        header::CACHE_CONTROL,
                        HeaderValue::from_static("public, max-age=31536000, immutable"),
                    ),
                ],
                body,
            )
                .into_response())
        }
    }
}

async fn handle_v2_download_plan(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DownloadPlanRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let max_attempts = req.items.len().saturating_add(2).clamp(2, 16);
    let mut attempts = 0usize;
    loop {
        let st = Arc::clone(&state);
        let req_clone = req.clone();
        match run_blocking(move || st.create_download_plan_v2(req_clone)).await {
            Ok(res) => return Ok(Json(res)),
            Err(err) => {
                attempts += 1;
                if attempts < max_attempts
                    && maybe_auto_hydrate_remote_stub(&state, &err).await?
                {
                    continue;
                }
                return Err(err);
            }
        }
    }
}

async fn handle_v2_execute_download(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExecuteDownloadRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.execute_download_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_download_content(
    State(state): State<Arc<AppState>>,
    AxumPath(download_id): AxumPath<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let range_hdr = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let st_art = Arc::clone(&state);
    let art = run_blocking(move || st_art.get_download_artifact_v2(&download_id)).await?;
    let total_len = art.total_bytes;
    let etag = format!("\"{}\"", art.blake3_hash);
    let disposition = build_content_disposition(&art.file_name);

    let parsed = parse_http_byte_range(range_hdr.as_deref(), total_len);
    match parsed {
        ParsedRange::Unsatisfiable => Ok((
            StatusCode::RANGE_NOT_SATISFIABLE,
            [(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes */{total_len}"))
                    .unwrap_or_else(|_| HeaderValue::from_static("bytes */0")),
            )],
        )
            .into_response()),
        ParsedRange::Partial {
            start,
            end_inclusive,
        } => {
            let p = art.file_path.clone();
            let part_len = end_inclusive - start + 1;
            let reader = run_blocking(move || {
                let mut file =
                    std::fs::File::open(p).map_err(|e| ApiError::internal(e.to_string()))?;
                file.seek(SeekFrom::Start(start))
                    .map_err(|e| ApiError::internal(e.to_string()))?;
                Ok(file.take(part_len))
            })
            .await?;
            let body = body_from_blocking_reader(crate::transfer_telemetry::CountingDownloadReader::new(
        reader,
        Arc::clone(&state.transfers),
    ));
            let content_range = format!("bytes {start}-{end_inclusive}/{total_len}");
            Ok((
                StatusCode::PARTIAL_CONTENT,
                [
                    (header::CONTENT_TYPE, HeaderValue::from_static(art.content_type)),
                    (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
                    (
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&content_range)
                            .unwrap_or_else(|_| HeaderValue::from_static("bytes 0-0/0")),
                    ),
                    (
                        header::CONTENT_LENGTH,
                        HeaderValue::from_str(&part_len.to_string())
                            .unwrap_or_else(|_| HeaderValue::from_static("0")),
                    ),
                    (
                        header::ETAG,
                        HeaderValue::from_str(&etag)
                            .unwrap_or_else(|_| HeaderValue::from_static("\"\"")),
                    ),
                    (
                        header::CONTENT_DISPOSITION,
                        HeaderValue::from_str(&disposition)
                            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
                    ),
                ],
                body,
            )
                .into_response())
        }
        ParsedRange::Full => {
            // Bounded-memory streaming for multi-GB ZIP64 & raw downloads!
            let p = art.file_path.clone();
            let file = run_blocking(move || {
                std::fs::File::open(p).map_err(|e| ApiError::internal(e.to_string()))
            })
            .await?;
            let body = body_from_blocking_reader(file);
            Ok((
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, HeaderValue::from_static(art.content_type)),
                    (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
                    (
                        header::CONTENT_LENGTH,
                        HeaderValue::from_str(&total_len.to_string())
                            .unwrap_or_else(|_| HeaderValue::from_static("0")),
                    ),
                    (
                        header::ETAG,
                        HeaderValue::from_str(&etag)
                            .unwrap_or_else(|_| HeaderValue::from_static("\"\"")),
                    ),
                    (
                        header::CONTENT_DISPOSITION,
                        HeaderValue::from_str(&disposition)
                            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
                    ),
                ],
                body,
            )
                .into_response())
        }
    }
}

async fn handle_v2_restore_plan(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RestorePlanRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.create_restore_plan_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_execute_restore(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExecuteRestoreV2Request>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.execute_restore_v2(req)).await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// M3 / M3G Chunk, Storage Stats, Estimate, GC & Sync Handlers
// -----------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct PutChunkQuery {
    #[serde(default)]
    raw: bool,
}

async fn handle_v2_check_chunks(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ChunkCheckRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.check_chunks_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_put_chunk(
    State(state): State<Arc<AppState>>,
    AxumPath(hash): AxumPath<String>,
    Query(query): Query<PutChunkQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let try_compress = !query.raw;
    let (codec, expected_raw_size) = extract_codec_headers(&headers)?;
    state.transfers.record_upload_bytes(body.len() as u64);
    let res = run_blocking(move || {
        state.put_verified_chunk_v2_with_codec(
            &hash,
            &body,
            try_compress,
            codec.as_deref(),
            expected_raw_size,
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_v2_get_chunk(
    State(state): State<Arc<AppState>>,
    AxumPath(hash): AxumPath<String>,
) -> Result<Response, ApiError> {
    let etag = format!("\"{}\"", hash.trim().to_ascii_lowercase());
    let st_chunk = Arc::clone(&state);
    let reader = run_blocking(move || st_chunk.open_chunk_stream_reader_v2(&hash)).await?;
    let body = body_from_blocking_reader(crate::transfer_telemetry::CountingDownloadReader::new(
        reader,
        Arc::clone(&state.transfers),
    ));
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            ),
            (
                header::ETAG,
                HeaderValue::from_str(&etag).unwrap_or_else(|_| HeaderValue::from_static("\"\"")),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            ),
        ],
        body,
    )
        .into_response())
}

async fn handle_v2_sync_prepare(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SyncPrepareRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.sync_prepare_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_sync_finalize(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SyncFinalizeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.sync_finalize_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_storage_stats(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.storage_stats_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_storage_estimate(
    State(state): State<Arc<AppState>>,
    Json(req): Json<StorageEstimateHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.estimate_storage_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_gc(
    State(state): State<Arc<AppState>>,
    body: Option<Json<GcV2HttpRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.gc_v2(req)).await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// M2W Personal Workspace Handlers
// -----------------------------------------------------------------------------

async fn resolve_remote_ctx_for_copy(
    state: &Arc<AppState>,
    ws_or_copy_id: &str,
    explicit_copy_id: Option<&str>,
    remote_url_override: Option<&str>,
    api_token_override: Option<&str>,
) -> vault_core::RemoteVerificationContext {
    let s = Arc::clone(state);
    let id_owned = ws_or_copy_id.to_string();
    let copy_owned = explicit_copy_id.map(ToOwned::to_owned);
    let meta = run_blocking(move || {
        let settings = s.get_settings()?;
        let copy = s.resolve_working_copy_meta(&id_owned, copy_owned.as_deref()).ok();
        Ok((settings, copy))
    })
    .await;

    let Ok((settings, maybe_copy)) = meta else {
        return vault_core::RemoteVerificationContext::default();
    };
    let remote_url = remote_url_override
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .unwrap_or(&settings.remote_vault_url);

    if let Some(copy) = maybe_copy {
        let auth = crate::sync_client::RemoteAuthHeaders::from_state_with_overrides(
            state,
            api_token_override,
            None,
            None,
        )
        .unwrap_or_else(|_| {
            crate::sync_client::RemoteAuthHeaders::from_settings(
                &settings,
                api_token_override,
                None,
                None,
            )
        });
        probe_remote_verification_context(
            remote_url,
            &auth,
            &copy.asset_id,
            &copy.branch_name,
            copy.base_commit_id.as_deref(),
        )
        .await
    } else {
        vault_core::RemoteVerificationContext::default()
    }
}

async fn handle_v2_list_workspaces(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_workspaces_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_bind_or_fetch_workspace(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BindOrFetchWorkspaceHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let remote_ctx = vault_core::RemoteVerificationContext::default();
    let res = run_blocking(move || state.bind_or_fetch_workspace_v2(req, &remote_ctx)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_workspace_status(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let (remote_configured, remote_reachable, per_copy_ctxs) =
        probe_workspace_remote_contexts(&state, &id, None, None).await;
    let res = run_blocking(move || {
        state.get_workspace_status_v2(
            &id,
            false,
            remote_configured,
            remote_reachable,
            &per_copy_ctxs,
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_v2_workspace_refresh(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let (remote_configured, remote_reachable, per_copy_ctxs) =
        probe_workspace_remote_contexts(&state, &id, None, None).await;
    let res = run_blocking(move || {
        state.get_workspace_status_v2(
            &id,
            true,
            remote_configured,
            remote_reachable,
            &per_copy_ctxs,
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_v2_workspace_plan(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<WorkspaceActionPlanHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let remote_ctx = resolve_remote_ctx_for_copy(
        &state,
        &id,
        req.copy_id.as_deref(),
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
    )
    .await;
    let res = run_blocking(move || state.plan_workspace_action_v2(&id, req, &remote_ctx)).await?;
    Ok(Json(res))
}

async fn handle_v2_workspace_apply(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<WorkspaceApplyHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let copy_id_opt = {
        let s = Arc::clone(&state);
        let pid = req.plan_id.clone();
        run_blocking(move || Ok(s.get_frozen_workspace_plan(&pid).ok().map(|p| p.core_plan.copy_id)))
            .await
            .ok()
            .flatten()
    };
    let remote_ctx = resolve_remote_ctx_for_copy(
        &state,
        &id,
        copy_id_opt.as_deref(),
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
    )
    .await;
    let res = run_blocking(move || state.apply_workspace_plan_v2(req, &remote_ctx)).await?;
    Ok(Json(res))
}

async fn handle_v2_workspace_submit(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<WorkspaceSubmitHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let push_to_nas = req.push_to_nas;
    let remote_url_override = req.remote_url.clone();
    let api_token_override = req.api_token.clone();
    let remote_ctx = vault_core::RemoteVerificationContext::default();

    let s = Arc::clone(&state);
    let (copy_id, mut submit_resp) =
        run_blocking(move || s.submit_workspace_changes_local_v2(&id, req, &remote_ctx)).await?;

    if push_to_nas {
        if let Ok(sync_res) = drain_outbox_to_remote(
            Arc::clone(&state),
            copy_id.clone(),
            remote_url_override,
            api_token_override,
        )
        .await
        {
            submit_resp.uploaded_bytes = sync_res.uploaded_bytes;
            if let Some(entry) = sync_res
                .outbox
                .iter()
                .find(|o| o.id == submit_resp.outbox_id)
            {
                submit_resp.outbox_status = entry.status.clone();
                submit_resp.error_code = entry.error_code.clone();
                submit_resp.error_message = entry.error_message.clone();
            }
        }
    }

    Ok((StatusCode::CREATED, Json(submit_resp)))
}

async fn handle_v2_workspace_outbox_sync(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<OutboxSyncHttpRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let target = req
        .copy_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let res = drain_outbox_to_remote(state, target, req.remote_url, req.api_token).await?;
    Ok(Json(res))
}

async fn handle_v2_list_shelves(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_shelves_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_create_shelf(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<CreateShelfHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let remote_ctx = vault_core::RemoteVerificationContext::default();
    let res = run_blocking(move || state.create_shelf_v2(&id, req, &remote_ctx)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_apply_shelf(
    State(state): State<Arc<AppState>>,
    AxumPath((id, sid)): AxumPath<(String, String)>,
    body: Option<Json<ApplyShelfHttpRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let remote_ctx = vault_core::RemoteVerificationContext::default();
    let res = run_blocking(move || state.apply_shelf_v2(&id, &sid, req, &remote_ctx)).await?;
    Ok(Json(res))
}

async fn handle_v2_delete_shelf(
    State(state): State<Arc<AppState>>,
    AxumPath((_id, sid)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let deleted = run_blocking(move || state.delete_shelf_v2(&sid)).await?;
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

// -----------------------------------------------------------------------------
// M4L Read-Only Analysis & Compatibility Handlers
// -----------------------------------------------------------------------------

async fn handle_v2_file_analysis(
    State(state): State<Arc<AppState>>,
    AxumPath((commit_id, file_id)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.analyze_commit_file_v2(&commit_id, &file_id)).await?;
    Ok(Json(res))
}

async fn handle_v2_compatibility_preview(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CompatibilityPreviewRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.preview_compatibility_v2(req)).await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// Wave 3 Handlers (M4 Parts, M5 Media, M6 3D Preview, M7-M9 Assemblies & Jobs)
// -----------------------------------------------------------------------------

async fn handle_v2_index_parts(
    State(state): State<Arc<AppState>>,
    Json(req): Json<IndexPartsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.index_parts_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_search_parts(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SearchPartsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.search_parts_v2(query)).await?;
    Ok(Json(res))
}

async fn handle_v2_update_part_binding(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<vault_core::UpdatePartBindingInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.update_part_binding_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_extract_part(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<ExtractPartRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.extract_part_v2(&id, req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_get_media_tracks(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_media_tracks_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_preview_audio_pairings(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PreviewAudioPairingsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.preview_audio_pairings_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_save_media_tracks(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SaveMediaTracksRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.save_media_tracks_v2(&id, req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_get_audio_info(
    State(state): State<Arc<AppState>>,
    AxumPath((commit_id, file_id)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_audio_info_v2(&commit_id, &file_id)).await?;
    Ok(Json(res))
}

async fn handle_v2_get_preview_3d(
    State(state): State<Arc<AppState>>,
    AxumPath(commit_id): AxumPath<String>,
    Query(query): Query<Preview3dQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_preview_3d_v2(&commit_id, query)).await?;
    Ok(Json(res))
}

async fn handle_v2_get_commit_preview_sources(
    State(state): State<Arc<AppState>>,
    AxumPath(commit_id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_commit_preview_sources_v2(&commit_id)).await?;
    Ok(Json(res))
}

async fn handle_v2_generate_commit_preview_glb(
    State(state): State<Arc<AppState>>,
    AxumPath(commit_id): AxumPath<String>,
    body: Option<Json<GenerateCommitPreviewGlbRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.generate_commit_preview_glb_v2(&commit_id, req)).await?;
    Ok(Json(res))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PutPreviewGlbQuery {
    vertex_count: Option<u64>,
    face_count: Option<u64>,
    generator: Option<String>,
}

async fn handle_v2_get_preview_glb(
    State(state): State<Arc<AppState>>,
    AxumPath(source_hash): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_blob_preview_glb_v2(&source_hash)).await?;
    Ok(Json(res))
}

async fn handle_v2_put_preview_glb(
    State(state): State<Arc<AppState>>,
    AxumPath(source_hash): AxumPath<String>,
    Query(query): Query<PutPreviewGlbQuery>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, ApiError> {
    if !crate::v2_preview3d::is_valid_blake3_hex(&source_hash) {
        return Err(ApiError::bad_request(format!(
            "Invalid source BLAKE3 hash: '{source_hash}'"
        )));
    }
    let expected_glb_hash = headers
        .get("x-vault-glb-hash")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let vertex_count = headers
        .get("x-vault-vertex-count")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .or(query.vertex_count)
        .unwrap_or(0);
    let face_count = headers
        .get("x-vault-face-count")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .or(query.face_count)
        .unwrap_or(0);
    let generator = headers
        .get("x-vault-generator")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(query.generator)
        .unwrap_or_default();

    let staging_dir = {
        let s = Arc::clone(&state);
        run_blocking(move || Ok(s.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_path = staging_dir.join(format!(
        ".tmp-upload-preview-glb-{}.part",
        uuid::Uuid::new_v4()
    ));
    let tmp_guard = Arc::new(TempFileGuard(tmp_path.clone()));

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Bytes>(4);
    let writer_path = tmp_path.clone();
    let writer_guard = Arc::clone(&tmp_guard);
    let writer_task = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let _guard = writer_guard;
        if let Some(parent) = writer_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
        }
        let file = std::fs::File::create(&writer_path)
            .map_err(|e| ApiError::internal(format!("Create GLB temp file failed: {e}")))?;
        let mut writer = std::io::BufWriter::with_capacity(128 * 1024, file);
        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| ApiError::internal(format!("Write GLB temp file failed: {e}")))?;
        }
        writer
            .flush()
            .map_err(|e| ApiError::internal(format!("Flush GLB temp file failed: {e}")))?;
        Ok(())
    });

    let mut total_written: u64 = 0;
    let mut stream = std::pin::pin!(body.into_data_stream());
    let mut stream_err: Option<ApiError> = None;
    while let Some(next) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match next {
            Ok(chunk) => {
                total_written = total_written.saturating_add(chunk.len() as u64);
                if total_written > crate::v2_preview3d::MAX_PREVIEW_GLB_BYTES {
                    stream_err = Some(ApiError {
                        status: StatusCode::PAYLOAD_TOO_LARGE,
                        message: "GLB 预览文件超过 128 MiB 上限".to_string(),
                        error_code: Some("GLB_TOO_LARGE"),
                        extra: None,
                    });
                    break;
                }
                if !chunk.is_empty() && tx.send(chunk).await.is_err() {
                    break;
                }
            }
            Err(err) => {
                stream_err = Some(ApiError::bad_request(format!(
                    "GLB upload body stream error: {err}"
                )));
                break;
            }
        }
    }
    drop(tx);
    let writer_res = writer_task
        .await
        .map_err(|e| ApiError::internal(format!("GLB writer task join error: {e}")))?;
    if let Some(err) = stream_err {
        return Err(err);
    }
    writer_res?;

    let res = run_blocking(move || {
        state.put_verified_blob_preview_glb_file_v2(
            &source_hash,
            &tmp_path,
            expected_glb_hash.as_deref(),
            vertex_count,
            face_count,
            &generator,
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_v2_resolve_assembly(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ResolveAssemblyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.resolve_assembly_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_save_assembly(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SaveAssemblyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.save_assembly_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_build_assembly(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BuildAssemblyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.build_assembly_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_create_adaptation(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateAdaptationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.create_adaptation_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_list_jobs(
    State(state): State<Arc<AppState>>,
    Query(query): Query<JobsListQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_jobs_v2(query.limit)).await?;
    Ok(Json(res))
}

async fn handle_v2_get_job(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_job_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_cancel_job(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.cancel_job_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_list_saved_assemblies(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_saved_assemblies_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_list_branch_compositions(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_branch_compositions_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_upsert_branch_composition(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<vault_core::UpsertBranchCompositionInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.upsert_branch_composition_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_delete_branch_composition(
    State(state): State<Arc<AppState>>,
    AxumPath((id, comp_id)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.delete_branch_composition_v2(&id, &comp_id)).await?;
    Ok(Json(res))
}

async fn handle_v2_preview_branch_sync(
    State(state): State<Arc<AppState>>,
    AxumPath(comp_id): AxumPath<String>,
    body: Option<Json<PreviewBranchSyncRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.preview_branch_sync_v2(&comp_id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_execute_branch_sync(
    State(state): State<Arc<AppState>>,
    AxumPath(comp_id): AxumPath<String>,
    body: Option<Json<ExecuteBranchSyncRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.execute_branch_sync_v2(&comp_id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_propagate_branch_sync(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<PropagateBranchSyncRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.propagate_branch_sync_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_mark_shadow_synced(
    State(state): State<Arc<AppState>>,
    AxumPath(comp_id): AxumPath<String>,
    body: Option<Json<MarkShadowSyncedRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.mark_shadow_synced_v2(&comp_id, req)).await?;
    Ok(Json(res))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncCompositionsQuery {
    commit_id: Option<String>,
}

async fn handle_v2_get_part_slots(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_part_slots_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_save_part_slots(
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdatePartSlotsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.save_part_slots_v2(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_verify_commit_assembly(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<VerifyCommitAssemblyRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_blocking(move || state.verify_commit_assembly_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_sync_post_compositions(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SyncCompositionsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.import_synced_compositions(req)).await?;
    Ok(Json(res))
}

async fn handle_v2_sync_get_compositions(
    State(state): State<Arc<AppState>>,
    AxumPath(asset_id): AxumPath<String>,
    Query(query): Query<SyncCompositionsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || {
        state.get_sync_compositions_bundle(&asset_id, query.commit_id.as_deref())
    })
    .await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// Custom Library Groups / Categories Handlers (#108)
// -----------------------------------------------------------------------------

async fn handle_v2_list_categories(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_categories_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_create_category(
    State(state): State<Arc<AppState>>,
    Json(req): Json<vault_core::CreateCategoryInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.create_category_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_update_category(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<vault_core::UpdateCategoryInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.update_category_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_delete_category(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.delete_category_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_set_asset_categories(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<vault_core::SetAssetCategoriesInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.set_asset_categories_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_batch_assign_category(
    State(state): State<Arc<AppState>>,
    Json(req): Json<vault_core::BatchAssignCategoryInput>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.batch_assign_category_v2(req)).await?;
    Ok(Json(res))
}

// -----------------------------------------------------------------------------
// Reference Image / Concept & 3-View Library Handlers (#202)
// -----------------------------------------------------------------------------

async fn handle_v2_list_references(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListReferencesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_references_v2(query)).await?;
    Ok(Json(res))
}

async fn handle_v2_create_reference(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateReferenceRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.create_reference_v2(req)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_upload_reference_image(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<UploadReferenceImageQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let res = run_blocking(move || {
        state.upload_reference_image_v2(
            &id,
            &body,
            query.file_name.as_deref(),
            content_type.as_deref(),
            query.message.as_deref(),
            query.version_label.as_deref(),
            query.replace_existing.unwrap_or(false),
        )
    })
    .await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_update_reference(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateReferenceRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.update_reference_v2(&id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_delete_reference(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.delete_reference_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_delete_reference_image(
    State(state): State<Arc<AppState>>,
    AxumPath((id, file_id)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.delete_reference_image_v2(&id, &file_id)).await?;
    Ok(Json(res))
}

async fn handle_v2_list_reference_versions(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.list_reference_versions_v2(&id)).await?;
    Ok(Json(res))
}

async fn handle_v2_get_reference_version(
    State(state): State<Arc<AppState>>,
    AxumPath((id, version_id)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_reference_version_v2(&id, &version_id)).await?;
    Ok(Json(res))
}

async fn handle_v2_create_reference_version(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    req: Option<Json<CreateReferenceVersionRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let body = req.map(|Json(r)| r).unwrap_or_default();
    let res = run_blocking(move || state.create_reference_version_v2(&id, body)).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_v2_update_reference_version(
    State(state): State<Arc<AppState>>,
    AxumPath((id, version_id)): AxumPath<(String, String)>,
    Json(req): Json<UpdateReferenceVersionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res =
        run_blocking(move || state.update_reference_version_v2(&id, &version_id, req)).await?;
    Ok(Json(res))
}

async fn handle_v2_restore_reference_version(
    State(state): State<Arc<AppState>>,
    AxumPath((id, version_id)): AxumPath<(String, String)>,
    req: Option<Json<RestoreReferenceVersionRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let body = req.map(|Json(r)| r).unwrap_or_default();
    let res =
        run_blocking(move || state.restore_reference_version_v2(&id, &version_id, body)).await?;
    Ok(Json(res))
}

async fn handle_v2_get_reference_type_labels(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_reference_type_labels_v2()).await?;
    Ok(Json(res))
}

async fn handle_v2_update_reference_type_labels(
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdateReferenceTypeLabelsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.update_reference_type_labels_v2(req)).await?;
    Ok(Json(res))
}
