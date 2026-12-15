use crate::api_types::{
    BlobCheckRequest, CompareVersionsRequest, CreateVersionHttpRequest, ExportReleaseHttpRequest,
    GenerateThumbnailsRequest, LaunchExternalRequest, RestoreVersionHttpRequest,
    ScanWorkspaceRequest, SetReleaseHttpRequest, SyncPullRequest, SyncPushRequest,
    SyncTestRequest,
};
use crate::service::{ApiError, AppState};
use crate::sync_client;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use vault_core::{AppSettings, SyncReceiveVersionPayload};

pub const DEFAULT_API_HOST: &str = "127.0.0.1";
pub const DEFAULT_API_PORT: u16 = 17420;

#[derive(Debug, Deserialize)]
struct RawFileQuery {
    path: String,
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

    // Always allow CORS preflight and unauthenticated healthchecks (Docker HEALTHCHECK)
    if req.method() == Method::OPTIONS || req.uri().path() == "/api/health" {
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
        .layer(DefaultBodyLimit::disable());

    let api = Router::new()
        .route("/api/health", get(handle_health))
        .route("/api/library", get(handle_get_library))
        .route("/api/scan", post(handle_scan_workspace))
        .route("/api/variants/:id", get(handle_get_variant_detail))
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
