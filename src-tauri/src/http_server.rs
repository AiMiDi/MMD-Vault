use crate::api_types::{
    BlobCheckRequest, CompareVersionsRequest, CreateCommitV2HttpRequest, CreateRefV2Request,
    CreateVersionHttpRequest, ExportReleaseHttpRequest, GenerateThumbnailsRequest,
    LaunchExternalRequest, MergePreviewV2Request, RestoreVersionHttpRequest, ScanWorkspaceRequest,
    SetReleaseHttpRequest, SyncPullRequest, SyncPushRequest, SyncTestRequest,
    UpdateVariantHttpRequest,
};
use crate::image_meta::content_type_for_path;
use crate::service::{ApiError, AppState};
use crate::sync_client;
use crate::v2_downloads::{
    build_content_disposition, parse_http_byte_range, read_file_slice, DownloadPlanRequest,
    ExecuteDownloadRequest, ExecuteRestoreV2Request, ParsedRange, RestorePlanRequest,
};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use vault_core::{AppSettings, MergeCommitInput, SyncReceiveVersionPayload};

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

async fn run_blocking<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(format!("Worker task join error: {e}")))?
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn extract_query_token(query: Option<&str>) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        if let Some(val) = pair.strip_prefix("token=") {
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

async fn api_token_auth_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let Some(expected) = state.api_token() else {
        return next.run(req).await;
    };

    // Always allow CORS preflight, Docker HEALTHCHECK, and capability probe
    if req.method() == Method::OPTIONS
        || req.uri().path() == "/api/health"
        || req.uri().path() == "/api/v2/capabilities"
    {
        return next.run(req).await;
    }

    // Only protect `/api/*` routes (so static Web UI assets load normally)
    if !req.uri().path().starts_with("/api/") {
        return next.run(req).await;
    }

    let provided = req
        .headers()
        .get("x-vault-token")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .or_else(|| {
            req.headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
                .map(|s| s.trim().to_string())
        })
        .or_else(|| extract_query_token(req.uri().query()));

    match provided {
        Some(ref tok) if constant_time_eq(tok.as_bytes(), expected.as_bytes()) => {
            next.run(req).await
        }
        _ => ApiError::unauthorized("Unauthorized: invalid or missing API token").into_response(),
    }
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
        .allow_headers(Any);

    // Blob upload route allows arbitrarily large .blend / .pmx / 4K texture payloads
    let blob_routes = Router::new()
        .route("/api/blobs/:hash", get(handle_blob_raw).put(handle_put_blob))
        .route(
            "/api/variants/:id/thumbnail",
            put(handle_upload_variant_thumbnail),
        )
        .layer(DefaultBodyLimit::disable());

    let api = Router::new()
        .route("/api/health", get(handle_health))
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
        .route("/api/v2/merges/preview", post(handle_v2_merge_preview))
        .route("/api/v2/merges/commit", post(handle_v2_merge_commit))
        .route("/api/v2/commits/:id/manifest", get(handle_v2_commit_manifest))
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
        .merge(blob_routes)
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            api_token_auth_middleware,
        ))
        .with_state(state)
        .layer(cors);

    if let Some(dir) = static_dir {
        if dir.is_dir() {
            let index = dir.join("index.html");
            let serve_dir = ServeDir::new(&dir).not_found_service(ServeFile::new(index));
            return api.fallback_service(serve_dir);
        }
    }

    api
}

pub async fn serve_http_api(
    state: Arc<AppState>,
    host: &str,
    port: u16,
    static_dir: Option<PathBuf>,
) -> Result<(), String> {
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .map_err(|e| format!("Invalid bind address {host}:{port}: {e}"))?;

    let router = build_router(state, static_dir);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("Failed to bind HTTP API on {addr}: {e}"))?;

    tracing::info!("Model Manager HTTP API listening on http://{addr}");
    axum::serve(listener, router)
        .await
        .map_err(|e| format!("HTTP server error: {e}"))
}

async fn handle_health(State(state): State<Arc<AppState>>) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.health()).await?;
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
    let (bytes, mime) = run_blocking(move || state.read_raw_file(&query.path)).await?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            ),
        ],
        bytes,
    )
        .into_response())
}

async fn handle_blob_raw(
    State(state): State<Arc<AppState>>,
    AxumPath(hash): AxumPath<String>,
) -> Result<Response, ApiError> {
    let (bytes, mime) = run_blocking(move || state.read_blob_raw(&hash)).await?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            ),
        ],
        bytes,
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
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.put_verified_blob(&hash, &body)).await?;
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
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let res = run_blocking(move || {
        state.upload_variant_thumbnail(&id, &body, content_type.as_deref())
    })
    .await?;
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

async fn handle_v2_commit_file_content(
    State(state): State<Arc<AppState>>,
    AxumPath((commit_id, file_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let range_hdr = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let (vf, handle) =
        run_blocking(move || state.open_commit_file_v2(&commit_id, &file_id)).await?;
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
            let slice = run_blocking(move || {
                handle.read_range(start, end_inclusive).map_err(ApiError::from)
            })
            .await?;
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
                        HeaderValue::from_str(&slice.len().to_string())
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
                slice,
            )
                .into_response())
        }
        ParsedRange::Full => {
            let bytes = run_blocking(move || handle.read_all().map_err(ApiError::from)).await?;
            Ok((
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
                    (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
                    (
                        header::CONTENT_LENGTH,
                        HeaderValue::from_str(&bytes.len().to_string())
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
                bytes,
            )
                .into_response())
        }
    }
}

async fn handle_v2_download_plan(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DownloadPlanRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.create_download_plan_v2(req)).await?;
    Ok(Json(res))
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

    let art = run_blocking(move || state.get_download_artifact_v2(&download_id)).await?;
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
            let slice = run_blocking(move || read_file_slice(&p, start, end_inclusive)).await?;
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
                        HeaderValue::from_str(&slice.len().to_string())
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
                slice,
            )
                .into_response())
        }
        ParsedRange::Full => {
            let p = art.file_path.clone();
            let bytes = run_blocking(move || {
                std::fs::read(&p).map_err(|e| ApiError::internal(e.to_string()))
            })
            .await?;
            Ok((
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, HeaderValue::from_static(art.content_type)),
                    (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
                    (
                        header::CONTENT_LENGTH,
                        HeaderValue::from_str(&bytes.len().to_string())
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
                bytes,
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
