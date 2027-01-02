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
use std::collections::HashSet;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::compression::predicate::{DefaultPredicate, Predicate};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use vault_core::{
    AppSettings, ArchivedFileHandle, CasStore, CompressionKind, LayoutKind, MergeCommitInput,
    SyncReceiveVersionPayload,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_BLOB_PACK_ENTRIES: usize = 4_096;
const MAX_BLOB_PACK_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_BLOB_UPLOAD_BUNDLE_WIRE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CHUNK_UPLOAD_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ZSTD_SINGLE_BLOB_RAW_BYTES: u64 = 128 * 1024 * 1024 * 1024; // 128 GiB
const MAX_REFERENCE_IMAGE_UPLOAD_BYTES: u64 = 128 * 1024 * 1024;
const MAX_VARIANT_THUMBNAIL_UPLOAD_BYTES: u64 = 32 * 1024 * 1024;

async fn read_upload_body_metered(
    headers: &HeaderMap,
    body: Body,
    transfers: &crate::transfer_telemetry::TransferTelemetryHub,
    max_bytes: u64,
    label: &str,
) -> Result<Bytes, ApiError> {
    let mut reserve_cap: usize = 0;
    if let Some(cl_val) = headers.get(header::CONTENT_LENGTH) {
        if let Ok(cl_str) = cl_val.to_str() {
            if let Ok(cl) = cl_str.trim().parse::<u64>() {
                if cl > max_bytes {
                    return Err(ApiError {
                        status: StatusCode::PAYLOAD_TOO_LARGE,
                        message: format!(
                            "{label} exceeds {} MiB limit",
                            max_bytes / (1024 * 1024)
                        ),
                        error_code: Some("PAYLOAD_TOO_LARGE"),
                        extra: None,
                    });
                }
                reserve_cap = cl.min(max_bytes).min(4 * 1024 * 1024) as usize;
            }
        }
    }
    let mut out = Vec::with_capacity(reserve_cap);
    let mut total: u64 = 0;
    let mut stream = std::pin::pin!(body.into_data_stream());
    while let Some(next) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match next {
            Ok(chunk) => {
                if !chunk.is_empty() {
                    total = total.saturating_add(chunk.len() as u64);
                    if total > max_bytes {
                        return Err(ApiError {
                            status: StatusCode::PAYLOAD_TOO_LARGE,
                            message: format!(
                                "{label} exceeds {} MiB limit",
                                max_bytes / (1024 * 1024)
                            ),
                            error_code: Some("PAYLOAD_TOO_LARGE"),
                            extra: None,
                        });
                    }
                    transfers.record_upload_bytes(chunk.len() as u64);
                    out.extend_from_slice(&chunk);
                }
            }
            Err(err) => {
                return Err(ApiError::bad_request(format!(
                    "{label} body stream error: {err}"
                )));
            }
        }
    }
    Ok(Bytes::from(out))
}
const MAX_BLOB_DOWNLOAD_BUNDLE_HASHES: usize = 1024;
const MAX_BLOB_DOWNLOAD_BUNDLE_UNCOMPRESSED_BYTES: u64 = 48 * 1024 * 1024;
const INCOMPRESSIBLE_STORED_THRESHOLD_BYTES: u64 = 256;

/// Opt-in request header enabling zero-recompress `{hash}.zst` (`Stored`) entries in bundle ZIPs.
pub(crate) const ACCEPT_ZSTD_BUNDLE_HEADER: &str = "x-vault-accept-zstd-bundle";

pub(crate) fn request_accepts_zstd_bundle(headers: &HeaderMap, body_flag: bool) -> bool {
    if body_flag {
        return true;
    }
    headers
        .get(ACCEPT_ZSTD_BUNDLE_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

/// Parses a bundle ZIP entry name as either `{64-hex}` (`is_zstd = false`) or
/// `{64-hex}.zst` (`is_zstd = true`). Always returns the normalized lowercase 64-hex stem
/// so `{hash}` and `{hash}.zst` collide cleanly during deduplication.
pub(crate) fn parse_bundle_entry_hash(raw_name: &str, require_lowercase: bool) -> Option<(String, bool)> {
    let candidate = if require_lowercase {
        raw_name.to_string()
    } else {
        raw_name.trim().to_ascii_lowercase()
    };
    let (stem, is_zstd) = if let Some(s) = candidate.strip_suffix(".zst") {
        (s, true)
    } else {
        (candidate.as_str(), false)
    };
    // Validate directly without calling `is_valid_blake3_hex`, which trims inner whitespace
    // before `.zst` (e.g. `"{64-hex} .zst"` must be rejected cleanly).
    let valid = stem.len() == 64
        && stem
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if valid {
        Some((stem.to_string(), is_zstd))
    } else {
        None
    }
}

fn looks_incompressible_prefix(data: &[u8]) -> bool {
    if data.len() >= 8 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        return true;
    }
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        return true;
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return true;
    }
    if data.len() >= 4 && (&data[0..4] == b"PK\x03\x04" || &data[0..4] == b"\x28\xB5\x2F\xFD") {
        return true;
    }
    if data.len() >= 2 && &data[0..2] == b"\x1F\x8B" {
        return true;
    }
    false
}

/// Streams a CAS blob into a bundle `ZipWriter`.
/// - When `allow_zstd_entry` is true and the on-disk whole blob is already `CompressionKind::Zstd`,
///   writes `{hash}.zst` with `CompressionMethod::Stored` (zero decompress, zero re-compress).
/// - When `allow_zstd_entry` is true and the on-disk whole blob is `CompressionKind::None`,
///   writes `{hash}` with `Stored` (if `<= 256` bytes or incompressible magic) or `Deflated` level 1.
/// - When `allow_zstd_entry` is false (legacy clients), always writes `{hash}` with fast
///   `Deflated` level 1.
/// Returns `Ok(true)` if a `{hash}.zst` entry was written, `Ok(false)` otherwise.
pub(crate) fn write_blob_handle_to_zip<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    cas: &CasStore,
    hash: &str,
    handle: &ArchivedFileHandle,
    allow_zstd_entry: bool,
) -> Result<bool, ApiError> {
    let hash_lower = hash.trim().to_ascii_lowercase();
    let fast_deflate = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1));

    if handle.layout_kind == LayoutKind::WholeBlob {
        if let Some((path, comp, stored_size)) = cas.locate_existing_blob(&hash_lower)? {
            if allow_zstd_entry && comp == CompressionKind::Zstd {
                let file = std::fs::File::open(&path)
                    .map_err(|e| ApiError::internal(format!("Open raw CAS blob failed: {e}")))?;
                let entry_name = format!("{hash_lower}.zst");
                let stored_opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                zip.start_file(&entry_name, stored_opts)
                    .map_err(|e| ApiError::internal(format!("Bundle ZIP start_file failed: {e}")))?;
                let mut reader = BufReader::with_capacity(64 * 1024, file);
                std::io::copy(&mut reader, zip)
                    .map_err(|e| ApiError::internal(format!("Stream raw zstd blob failed: {e}")))?;
                return Ok(true);
            }
            if comp == CompressionKind::None {
                let mut file = std::fs::File::open(&path)
                    .map_err(|e| ApiError::internal(format!("Open raw CAS blob failed: {e}")))?;
                let mut head = [0u8; 12];
                let head_len = if allow_zstd_entry && stored_size > INCOMPRESSIBLE_STORED_THRESHOLD_BYTES {
                    let mut total = 0usize;
                    while total < head.len() {
                        let n = file
                            .read(&mut head[total..])
                            .map_err(|e| ApiError::internal(format!("Read CAS blob header failed: {e}")))?;
                        if n == 0 {
                            break;
                        }
                        total += n;
                    }
                    total
                } else {
                    0
                };
                let opts = if allow_zstd_entry
                    && (stored_size <= INCOMPRESSIBLE_STORED_THRESHOLD_BYTES
                        || looks_incompressible_prefix(&head[..head_len]))
                {
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
                } else {
                    fast_deflate
                };
                zip.start_file(&hash_lower, opts)
                    .map_err(|e| ApiError::internal(format!("Bundle ZIP start_file failed: {e}")))?;
                let mut reader =
                    std::io::Cursor::new(&head[..head_len]).chain(BufReader::with_capacity(64 * 1024, file));
                std::io::copy(&mut reader, zip)
                    .map_err(|e| ApiError::internal(format!("Stream CAS blob failed: {e}")))?;
                return Ok(false);
            }
        }
    }

    zip.start_file(&hash_lower, fast_deflate)
        .map_err(|e| ApiError::internal(format!("Bundle ZIP start_file failed: {e}")))?;
    handle.stream_to_writer(zip)?;
    Ok(false)
}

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
                        // Covers /api/blobs/download-bundle, /api/v2/tools/blobs/download-bundle,
                        // and /api/v2/skills/sync/bundle (all emit application/zip).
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

struct GuardedFileReader {
    file: std::fs::File,
    // Declared after `file` so Windows closes the OS handle before TempFileGuard removes the file.
    _guard: TempFileGuard,
}

impl Read for GuardedFileReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlobDownloadBundleRequest {
    hashes: Vec<String>,
    #[serde(default)]
    accept_zstd_entries: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BlobUploadBundleResponse {
    ok: bool,
    stored_blobs: u64,
    skipped_blobs: u64,
    total_bytes: u64,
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
        .route(
            "/api/blobs/upload-bundle",
            post(handle_upload_blob_bundle)
                .layer(DefaultBodyLimit::max(MAX_BLOB_UPLOAD_BUNDLE_WIRE_BYTES as usize)),
        )
        .route("/api/blobs/download-bundle", post(handle_download_blob_bundle))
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
        .route(
            "/api/v2/transfers/:task_id/cancel",
            post(handle_v2_cancel_transfer),
        )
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
        .merge(crate::v2_projects::project_routes())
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

pub async fn bind_http_listener(
    host: &str,
    port: u16,
    allow_ephemeral_fallback: bool,
) -> Result<(tokio::net::TcpListener, u16), String> {
    let addr = parse_bind_socket_addr(host, port)?;
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(err)
            if err.kind() == std::io::ErrorKind::AddrInUse
                && allow_ephemeral_fallback
                && port != 0 =>
        {
            tracing::warn!(
                "Port {addr} is already in use; falling back to an ephemeral port on {host}"
            );
            let fallback_addr = parse_bind_socket_addr(host, 0)?;
            tokio::net::TcpListener::bind(fallback_addr)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to bind HTTP API on {addr} (and ephemeral fallback {fallback_addr}): {e}"
                    )
                })?
        }
        Err(e) => return Err(format!("Failed to bind HTTP API on {addr}: {e}")),
    };
    let actual_port = listener
        .local_addr()
        .map_err(|e| format!("Failed to read bound HTTP listener address: {e}"))?
        .port();
    Ok((listener, actual_port))
}

pub async fn serve_http_on_listener(
    listener: tokio::net::TcpListener,
    state: Arc<AppState>,
    static_dir: Option<PathBuf>,
) -> Result<(), String> {
    let bound_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to read bound HTTP listener address: {e}"))?;
    let mirror_state = Arc::clone(&state);
    let router = build_router(state, static_dir);

    crate::v2_mirror::spawn_edge_mirror_scheduler(mirror_state);
    tracing::info!("Model Manager HTTP API listening on http://{bound_addr}");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .map_err(|e| format!("HTTP server error: {e}"))
}

pub async fn serve_http_api(
    state: Arc<AppState>,
    host: &str,
    port: u16,
    static_dir: Option<PathBuf>,
) -> Result<(), String> {
    let (listener, actual_port) = bind_http_listener(host, port, false).await?;
    state.set_actual_http_port(actual_port);
    serve_http_on_listener(listener, state, static_dir).await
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

async fn handle_v2_cancel_transfer(
    State(state): State<Arc<AppState>>,
    AxumPath(task_id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = crate::v2_tools::cancel_transfer_task_by_id(&state, &task_id).await?;
    Ok(Json(res))
}

async fn handle_get_library(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = run_blocking(move || state.get_library_tree()).await?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(res),
    ))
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
    if let Some(raw_size) = expected_raw_size {
        if raw_size > MAX_ZSTD_SINGLE_BLOB_RAW_BYTES || raw_size > i64::MAX as u64 {
            return Err(ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: format!(
                    "Blob declared X-Vault-Raw-Size ({raw_size} bytes) exceeds {} GiB limit",
                    MAX_ZSTD_SINGLE_BLOB_RAW_BYTES / (1024 * 1024 * 1024)
                ),
                error_code: Some("PAYLOAD_TOO_LARGE"),
                extra: None,
            });
        }
    }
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
        state.put_verified_blob_file_with_codec_capped(
            &hash,
            &tmp_path,
            precompressed_zstd,
            expected_raw_size,
            Some(MAX_ZSTD_SINGLE_BLOB_RAW_BYTES),
        )
    })
    .await?;
    Ok(Json(res))
}

async fn handle_upload_blob_bundle(
    State(state): State<Arc<AppState>>,
    body: Body,
) -> Result<Json<BlobUploadBundleResponse>, ApiError> {
    let staging_dir = {
        let s = Arc::clone(&state);
        run_blocking(move || Ok(s.cas_snapshot()?.staging_dir())).await?
    };
    let tmp_zip_path = staging_dir.join(format!(".tmp-upload-blob-bundle-{}.zip", uuid::Uuid::new_v4()));
    let tmp_zip_guard = Arc::new(TempFileGuard(tmp_zip_path.clone()));

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Bytes>(4);
    let writer_path = tmp_zip_path.clone();
    let writer_guard = Arc::clone(&tmp_zip_guard);
    let writer_task = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let _guard = writer_guard;
        if let Some(parent) = writer_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
        }
        let file = std::fs::File::create(&writer_path)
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

    let mut stream = std::pin::pin!(body.into_data_stream());
    let mut wire_bytes: u64 = 0;
    let mut stream_err: Option<ApiError> = None;
    while let Some(next) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match next {
            Ok(chunk) => {
                if !chunk.is_empty() {
                    wire_bytes = wire_bytes.saturating_add(chunk.len() as u64);
                    if wire_bytes > MAX_BLOB_UPLOAD_BUNDLE_WIRE_BYTES {
                        stream_err = Some(ApiError {
                            status: StatusCode::PAYLOAD_TOO_LARGE,
                            message: format!(
                                "Blob upload bundle exceeds {} MiB limit",
                                MAX_BLOB_UPLOAD_BUNDLE_WIRE_BYTES / (1024 * 1024)
                            ),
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
                    "Blob upload bundle stream error: {err}"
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

    let st_proc = Arc::clone(&state);
    let zip_path_proc = tmp_zip_path.clone();
    let stg_proc = staging_dir.clone();
    let keep_zip_guard = tmp_zip_guard;
    let resp = run_blocking(move || {
        let _zip_guard = keep_zip_guard;
        unpack_and_store_blob_bundle(&st_proc, &zip_path_proc, &stg_proc)
    })
    .await?;
    Ok(Json(resp))
}

fn unpack_and_store_blob_bundle(
    state: &AppState,
    zip_path: &std::path::Path,
    staging_dir: &std::path::Path,
) -> Result<BlobUploadBundleResponse, ApiError> {
    let cas = state.cas_snapshot()?;
    let file = std::fs::File::open(zip_path)
        .map_err(|e| ApiError::bad_request(format!("Invalid blob bundle ZIP: {e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| ApiError::bad_request(format!("Invalid blob bundle ZIP archive: {e}")))?;
    if archive.len() > MAX_BLOB_PACK_ENTRIES {
        return Err(ApiError::bad_request(format!(
            "Blob bundle contains too many entries ({}); max {}",
            archive.len(),
            MAX_BLOB_PACK_ENTRIES
        )));
    }

    let mut seen_hashes: HashSet<String> = HashSet::with_capacity(archive.len());
    let mut stored_blobs: u64 = 0;
    let mut skipped_blobs: u64 = 0;
    let mut total_extracted: u64 = 0;
    let mut total_decompressed: u64 = 0;
    let mut total_raw_bytes: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| ApiError::bad_request(format!("Read bundle entry #{idx} failed: {e}")))?;
        if entry.is_dir() {
            return Err(ApiError::bad_request(format!(
                "Blob bundle entry '{}' must be a file",
                entry.name()
            )));
        }
        let raw_name = entry.name().trim();
        let Some((hash, is_zstd)) = parse_bundle_entry_hash(raw_name, false) else {
            return Err(ApiError::bad_request(format!(
                "Invalid blake3 hash entry name in blob bundle: '{raw_name}'"
            )));
        };
        if !seen_hashes.insert(hash.clone()) {
            return Err(ApiError::bad_request(format!(
                "Duplicate blake3 hash entry in blob bundle: '{hash}'"
            )));
        }

        // Skip blobs already present both in CAS on disk and in SQLite `blobs` index.
        let already_in_cas = cas.locate_existing_blob(&hash).ok().flatten().is_some();
        let already_in_db = if already_in_cas {
            state
                .lock_engine()
                .ok()
                .and_then(|e| e.db().get_blob(&hash).ok().flatten())
                .is_some()
        } else {
            false
        };
        if already_in_cas && already_in_db {
            skipped_blobs += 1;
            continue;
        }

        let remaining = MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES.saturating_sub(total_extracted);
        if remaining == 0 {
            return Err(ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: format!(
                    "Blob bundle uncompressed payload exceeds {} MiB limit",
                    MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES / (1024 * 1024)
                ),
                error_code: Some("PAYLOAD_TOO_LARGE"),
                extra: None,
            });
        }
        let entry_cap = remaining.min(MAX_BLOB_PACK_ENTRY_BYTES);
        let read_limit = entry_cap.saturating_add(1);

        let part_path = staging_dir.join(format!(".tmp-unpack-blob-{}.part", uuid::Uuid::new_v4()));
        let part_guard = TempFileGuard(part_path.clone());
        let mut part_file = BufWriter::with_capacity(
            64 * 1024,
            std::fs::File::create(&part_path)
                .map_err(|e| ApiError::internal(format!("Create unpack temp file failed: {e}")))?,
        );

        let mut limited = entry.take(read_limit);
        let mut entry_bytes: u64 = 0;
        loop {
            let n = limited.read(&mut buf).map_err(|e| {
                ApiError::bad_request(format!("Decompress blob bundle entry '{hash}' failed: {e}"))
            })?;
            if n == 0 {
                break;
            }
            entry_bytes = entry_bytes.saturating_add(n as u64);
            total_extracted = total_extracted.saturating_add(n as u64);
            if entry_bytes > MAX_BLOB_PACK_ENTRY_BYTES {
                return Err(ApiError {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    message: format!(
                        "Blob bundle entry '{hash}' exceeds {} MiB limit",
                        MAX_BLOB_PACK_ENTRY_BYTES / (1024 * 1024)
                    ),
                    error_code: Some("PAYLOAD_TOO_LARGE"),
                    extra: None,
                });
            }
            if total_extracted > MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES {
                return Err(ApiError {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    message: format!(
                        "Blob bundle uncompressed payload exceeds {} MiB limit",
                        MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES / (1024 * 1024)
                    ),
                    error_code: Some("PAYLOAD_TOO_LARGE"),
                    extra: None,
                });
            }
            part_file
                .write_all(&buf[..n])
                .map_err(|e| ApiError::internal(format!("Write unpack temp file failed: {e}")))?;
        }
        part_file
            .flush()
            .map_err(|e| ApiError::internal(format!("Flush unpack temp file failed: {e}")))?;
        drop(part_file);

        let zstd_max_raw = if is_zstd {
            let remaining_decompressed =
                MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES.saturating_sub(total_decompressed);
            if remaining_decompressed == 0 {
                return Err(ApiError {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    message: format!(
                        "Blob bundle decompressed payload exceeds {} MiB limit",
                        MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES / (1024 * 1024)
                    ),
                    error_code: Some("PAYLOAD_TOO_LARGE"),
                    extra: None,
                });
            }
            Some(remaining_decompressed.min(MAX_BLOB_PACK_ENTRY_BYTES))
        } else {
            None
        };

        let put_res = state
            .put_verified_blob_file_with_codec_capped(
                &hash,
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
                            "Blob bundle zstd entry '{hash}' decompressed size exceeds limit"
                        ),
                        error_code: Some("PAYLOAD_TOO_LARGE"),
                        extra: None,
                    }
                } else {
                    err
                }
            })?;
        drop(part_guard);
        total_decompressed = total_decompressed.saturating_add(put_res.raw_size);
        if total_decompressed > MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES {
            return Err(ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: format!(
                    "Blob bundle decompressed payload exceeds {} MiB limit",
                    MAX_BLOB_PACK_TOTAL_EXTRACTED_BYTES / (1024 * 1024)
                ),
                error_code: Some("PAYLOAD_TOO_LARGE"),
                extra: None,
            });
        }
        total_raw_bytes = total_raw_bytes.saturating_add(put_res.raw_size);
        stored_blobs += 1;
    }

    Ok(BlobUploadBundleResponse {
        ok: true,
        stored_blobs,
        skipped_blobs,
        total_bytes: total_raw_bytes,
    })
}

async fn handle_download_blob_bundle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<BlobDownloadBundleRequest>,
) -> Result<Response, ApiError> {
    if body.hashes.is_empty() {
        return Err(ApiError::bad_request("hashes must not be empty"));
    }
    if body.hashes.len() > MAX_BLOB_DOWNLOAD_BUNDLE_HASHES {
        return Err(ApiError::bad_request(format!(
            "Too many hashes requested ({}); max {}",
            body.hashes.len(),
            MAX_BLOB_DOWNLOAD_BUNDLE_HASHES
        )));
    }
    let allow_zstd_entry = request_accepts_zstd_bundle(&headers, body.accept_zstd_entries);

    let mut seen = HashSet::with_capacity(body.hashes.len());
    let mut requested = Vec::with_capacity(body.hashes.len());
    for raw in body.hashes {
        let norm = raw.trim().to_ascii_lowercase();
        if !crate::v2_preview3d::is_valid_blake3_hex(&norm) {
            return Err(ApiError::bad_request(format!(
                "Invalid blake3 hash in bundle request: '{raw}'"
            )));
        }
        if seen.insert(norm.clone()) {
            requested.push(norm);
        }
    }

    let st_build = Arc::clone(&state);
    let (file, tmp_guard, zip_len, included_count, omitted_count) = run_blocking(move || {
        let io_read = st_build.acquire_storage_read()?;
        let cas = st_build.cas_snapshot()?;
        let staging_dir = cas.staging_dir();
        std::fs::create_dir_all(&staging_dir)
            .map_err(|e| ApiError::internal(format!("Create staging dir failed: {e}")))?;

        let tmp_path =
            staging_dir.join(format!(".tmp-dl-blob-bundle-{}.zip", uuid::Uuid::new_v4()));
        let tmp_guard = TempFileGuard(tmp_path.clone());
        let out_file = std::fs::File::create(&tmp_path)
            .map_err(|e| ApiError::internal(format!("Create blob bundle temp zip failed: {e}")))?;
        let mut zip = ZipWriter::new(BufWriter::with_capacity(128 * 1024, out_file));

        let mut total_uncompressed: u64 = 0;
        let mut included_count: usize = 0;
        let mut omitted_count: usize = 0;

        for hash in requested {
            let handle = match st_build.open_blob_handle(&hash) {
                Ok(h) => h,
                Err(e) if e.status == StatusCode::NOT_FOUND => {
                    omitted_count += 1;
                    continue;
                }
                Err(e) => return Err(e),
            };
            if total_uncompressed.saturating_add(handle.raw_size)
                > MAX_BLOB_DOWNLOAD_BUNDLE_UNCOMPRESSED_BYTES
            {
                omitted_count += 1;
                continue;
            }
            write_blob_handle_to_zip(&mut zip, &cas, &hash, &handle, allow_zstd_entry)?;
            total_uncompressed = total_uncompressed.saturating_add(handle.raw_size);
            included_count += 1;
        }

        let mut buf_writer = zip
            .finish()
            .map_err(|e| ApiError::internal(format!("Blob bundle ZIP finish failed: {e}")))?;
        buf_writer
            .flush()
            .map_err(|e| ApiError::internal(format!("Blob bundle ZIP flush failed: {e}")))?;
        drop(buf_writer);
        drop(io_read);

        let read_file = std::fs::File::open(&tmp_path)
            .map_err(|e| ApiError::internal(format!("Open blob bundle temp zip failed: {e}")))?;
        let zip_len = read_file
            .metadata()
            .map_err(|e| ApiError::internal(format!("Stat blob bundle temp zip failed: {e}")))?
            .len();
        Ok((read_file, tmp_guard, zip_len, included_count, omitted_count))
    })
    .await?;

    let reader = crate::transfer_telemetry::CountingDownloadReader::new(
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
        builder = builder.header("x-vault-bundle-count", val);
    }
    if let Ok(val) = HeaderValue::from_str(&omitted_count.to_string()) {
        builder = builder.header("x-vault-bundle-omitted", val);
    }
    builder
        .body(body)
        .map_err(|e| ApiError::internal(format!("Failed to build blob bundle response: {e}")))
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
    body: Body,
) -> Result<impl IntoResponse, ApiError> {
    let slot = query.slot.unwrap_or(0);
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let body = read_upload_body_metered(
        &headers,
        body,
        &state.transfers,
        MAX_VARIANT_THUMBNAIL_UPLOAD_BYTES,
        "Thumbnail upload",
    )
    .await?;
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
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(res),
    ))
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
    body: Body,
) -> Result<impl IntoResponse, ApiError> {
    let try_compress = !query.raw;
    let (codec, expected_raw_size) = extract_codec_headers(&headers)?;
    if let Some(raw_size) = expected_raw_size {
        if raw_size > MAX_CHUNK_UPLOAD_BYTES {
            return Err(ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: format!(
                    "Chunk declared X-Vault-Raw-Size ({raw_size} bytes) exceeds {} MiB limit",
                    MAX_CHUNK_UPLOAD_BYTES / (1024 * 1024)
                ),
                error_code: Some("PAYLOAD_TOO_LARGE"),
                extra: None,
            });
        }
    }
    let body = read_upload_body_metered(
        &headers,
        body,
        &state.transfers,
        MAX_CHUNK_UPLOAD_BYTES,
        "Chunk upload",
    )
    .await?;
    let res = run_blocking(move || {
        state.put_verified_chunk_v2_with_codec_capped(
            &hash,
            &body,
            try_compress,
            codec.as_deref(),
            expected_raw_size,
            Some(MAX_CHUNK_UPLOAD_BYTES),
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
                if !chunk.is_empty() {
                    state.transfers.record_upload_bytes(chunk.len() as u64);
                    if tx.send(chunk).await.is_err() {
                        break;
                    }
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
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(res),
    ))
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
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(res),
    ))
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
    body: Body,
) -> Result<impl IntoResponse, ApiError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let body = read_upload_body_metered(
        &headers,
        body,
        &state.transfers,
        MAX_REFERENCE_IMAGE_UPLOAD_BYTES,
        "Reference image upload",
    )
    .await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bind_http_listener_respects_ephemeral_fallback_flag() {
        let occupied = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind dummy listener");
        let occupied_port = occupied.local_addr().expect("dummy local addr").port();

        assert!(
            bind_http_listener("127.0.0.1", occupied_port, false)
                .await
                .is_err(),
            "server mode must fail when requested port is already occupied"
        );

        let (_fallback_listener, fallback_port) =
            bind_http_listener("127.0.0.1", occupied_port, true)
                .await
                .expect("desktop mode must fall back to an ephemeral port");
        assert_ne!(fallback_port, 0);
        assert_ne!(fallback_port, occupied_port);
    }

    #[tokio::test]
    async fn blob_upload_and_download_bundles_roundtrip_skip_dupes_and_enforce_bounds() {
        use axum::body::to_bytes;
        use axum::http::Request;
        use tempfile::TempDir;
        use tower::ServiceExt;

        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();

        let state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "server",
                false,
                false,
                None,
            )
            .unwrap(),
        );
        let app = build_router(Arc::clone(&state), None);

        let blob_a = b"alpha repetitive content ".repeat(40);
        let blob_b = b"beta binary\x00\xffpayload".to_vec();
        let hash_a = vault_core::CasStore::hash_bytes(&blob_a);
        let hash_b = vault_core::CasStore::hash_bytes(&blob_b);
        let missing_hash = "d".repeat(64);

        let mut upload_zip = Vec::new();
        {
            let mut zw = ZipWriter::new(std::io::Cursor::new(&mut upload_zip));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file(&hash_a, opts).unwrap();
            zw.write_all(&blob_a).unwrap();
            zw.start_file(&hash_b, opts).unwrap();
            zw.write_all(&blob_b).unwrap();
            zw.finish().unwrap();
        }

        // First upload stores both blobs
        let up_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(upload_zip.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(up_resp.status(), StatusCode::OK);
        let up_json: serde_json::Value =
            serde_json::from_slice(&to_bytes(up_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(up_json["ok"], true);
        assert_eq!(up_json["storedBlobs"], 2);
        assert_eq!(up_json["skippedBlobs"], 0);

        // Repeat upload skips both already-present blobs
        let up_resp2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(upload_zip))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(up_resp2.status(), StatusCode::OK);
        let up_json2: serde_json::Value =
            serde_json::from_slice(&to_bytes(up_resp2.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(up_json2["storedBlobs"], 0);
        assert_eq!(up_json2["skippedBlobs"], 2);

        // Reject invalid hash entry name on upload-bundle
        let mut bad_zip = Vec::new();
        {
            let mut zw = ZipWriter::new(std::io::Cursor::new(&mut bad_zip));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        let bad_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(bad_zip))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

        // Reject duplicate case-variant entry names on upload-bundle
        let mut dup_zip = Vec::new();
        {
            let mut zw = ZipWriter::new(std::io::Cursor::new(&mut dup_zip));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file(&hash_a, opts).unwrap();
            zw.write_all(&blob_a).unwrap();
            zw.start_file(hash_a.to_ascii_uppercase(), opts).unwrap();
            zw.write_all(&blob_a).unwrap();
            zw.finish().unwrap();
        }
        let dup_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(dup_zip))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dup_resp.status(), StatusCode::BAD_REQUEST);

        // Reject oversized entry (> 32 MiB) zip-bomb on upload-bundle
        let bomb_path = tmp.path().join("bomb_upload.zip");
        {
            let file = std::fs::File::create(&bomb_path).unwrap();
            let mut zw = ZipWriter::new(BufWriter::new(file));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            let bomb_hash = "e".repeat(64);
            let zeros_1m = vec![0u8; 1024 * 1024];
            zw.start_file(&bomb_hash, opts).unwrap();
            for _ in 0..33 {
                zw.write_all(&zeros_1m).unwrap();
            }
            zw.finish().unwrap();
        }
        let bomb_bytes = std::fs::read(&bomb_path).unwrap();
        let bomb_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/upload-bundle")
                    .header(header::CONTENT_TYPE, "application/zip")
                    .body(Body::from(bomb_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bomb_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // Download-bundle rejects invalid/empty requests
        let dl_empty = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/download-bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"hashes":[]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dl_empty.status(), StatusCode::BAD_REQUEST);

        let dl_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/download-bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"hashes":["not-hex"]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dl_bad.status(), StatusCode::BAD_REQUEST);

        // Download-bundle roundtrips present blobs and reports omitted missing blob (legacy plain mode)
        let dl_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/blobs/download-bundle")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "hashes": [hash_a, hash_b, missing_hash]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dl_resp.status(), StatusCode::OK);
        assert_eq!(dl_resp.headers().get(header::CONTENT_TYPE).unwrap(), "application/zip");
        assert_eq!(dl_resp.headers().get("x-vault-bundle-count").unwrap(), "2");
        assert_eq!(dl_resp.headers().get("x-vault-bundle-omitted").unwrap(), "1");
        let dl_zip = to_bytes(dl_resp.into_body(), 10 * 1024 * 1024).await.unwrap();
        let mut archive = ZipArchive::new(std::io::Cursor::new(&dl_zip)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut got_a = Vec::new();
        {
            let mut ea = archive.by_name(&hash_a).unwrap();
            assert_eq!(ea.compression(), CompressionMethod::Deflated);
            ea.read_to_end(&mut got_a).unwrap();
        }
        let mut got_b = Vec::new();
        archive.by_name(&hash_b).unwrap().read_to_end(&mut got_b).unwrap();
        assert_eq!(got_a, blob_a);
        assert_eq!(got_b, blob_b);

        // Opt-in zero-recompress download-bundle emits `{hash}.zst` Stored via header or body flag
        for via_header in [true, false] {
            let mut req_b = Request::builder()
                .method("POST")
                .uri("/api/blobs/download-bundle")
                .header(header::CONTENT_TYPE, "application/json");
            let payload = if via_header {
                req_b = req_b.header(ACCEPT_ZSTD_BUNDLE_HEADER, "1");
                serde_json::json!({ "hashes": [hash_a, hash_b] })
            } else {
                serde_json::json!({ "hashes": [hash_a, hash_b], "acceptZstdEntries": true })
            };
            let z_resp = app
                .clone()
                .oneshot(req_b.body(Body::from(payload.to_string())).unwrap())
                .await
                .unwrap();
            assert_eq!(z_resp.status(), StatusCode::OK);
            let z_zip = to_bytes(z_resp.into_body(), 10 * 1024 * 1024).await.unwrap();
            let mut z_arch = ZipArchive::new(std::io::Cursor::new(&z_zip)).unwrap();
            assert_eq!(z_arch.len(), 2);
            let mut raw_zst = Vec::new();
            {
                let mut ez = z_arch.by_name(&format!("{hash_a}.zst")).unwrap();
                assert_eq!(ez.compression(), CompressionMethod::Stored);
                ez.read_to_end(&mut raw_zst).unwrap();
            }
            assert_eq!(&raw_zst[0..4], b"\x28\xB5\x2F\xFD");
            let (disk_zst, disk_comp) = state.read_raw_blob_on_disk(&hash_a).unwrap().unwrap();
            assert_eq!(disk_comp, CompressionKind::Zstd);
            assert_eq!(raw_zst, disk_zst);

            // Re-upload `{hash}.zst` Stored into a fresh instance
            let tmp2 = tempfile::TempDir::new().unwrap();
            let st2 = Arc::new(
                AppState::initialize_with_full_auth_options(
                    Some(&tmp2.path().join("vault")),
                    Some(&tmp2.path().join("ws")),
                    None,
                    "server",
                    false,
                    false,
                    None,
                )
                .unwrap(),
            );
            let app2 = build_router(Arc::clone(&st2), None);
            let reup = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/blobs/upload-bundle")
                        .header(header::CONTENT_TYPE, "application/zip")
                        .body(Body::from(z_zip))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(reup.status(), StatusCode::OK);
            assert_eq!(st2.read_blob_bytes(&hash_a).unwrap(), blob_a);
            assert_eq!(st2.read_blob_bytes(&hash_b).unwrap(), blob_b);

            // Reject duplicate `{hash}` + `{hash}.zst` in same upload-bundle
            let mut mix_dup = Vec::new();
            {
                let mut zw = ZipWriter::new(std::io::Cursor::new(&mut mix_dup));
                let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                zw.start_file(&hash_a, stored).unwrap();
                zw.write_all(&blob_a).unwrap();
                zw.start_file(format!("{hash_a}.zst"), stored).unwrap();
                zw.write_all(&raw_zst).unwrap();
                zw.finish().unwrap();
            }
            let dup_mix_resp = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/blobs/upload-bundle")
                        .header(header::CONTENT_TYPE, "application/zip")
                        .body(Body::from(mix_dup))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(dup_mix_resp.status(), StatusCode::BAD_REQUEST);

            // Reject corrupted `.zst` (mismatched BLAKE3) fail-closed
            let bad_hash = "c".repeat(64);
            let mut bad_zst_zip = Vec::new();
            {
                let mut zw = ZipWriter::new(std::io::Cursor::new(&mut bad_zst_zip));
                let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                zw.start_file(format!("{bad_hash}.zst"), stored).unwrap();
                zw.write_all(&raw_zst).unwrap();
                zw.finish().unwrap();
            }
            let bad_zst_resp = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/blobs/upload-bundle")
                        .header(header::CONTENT_TYPE, "application/zip")
                        .body(Body::from(bad_zst_zip))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(bad_zst_resp.status(), StatusCode::BAD_REQUEST);
            assert!(st2.cas_snapshot().unwrap().locate_existing_blob(&bad_hash).unwrap().is_none());

            // Reject internal whitespace before `.zst` (prevents dedup bypass)
            let mut ws_zst_zip = Vec::new();
            {
                let mut zw = ZipWriter::new(std::io::Cursor::new(&mut ws_zst_zip));
                let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                zw.start_file(format!("{hash_a} .zst"), stored).unwrap();
                zw.write_all(&raw_zst).unwrap();
                zw.finish().unwrap();
            }
            let ws_resp = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/blobs/upload-bundle")
                        .header(header::CONTENT_TYPE, "application/zip")
                        .body(Body::from(ws_zst_zip))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(ws_resp.status(), StatusCode::BAD_REQUEST);

            // Reject tiny `.zst` bomb expanding past MAX_BLOB_PACK_ENTRY_BYTES (32 MiB) with 413
            if via_header {
                let tmp_bomb_src = tempfile::TempDir::new().unwrap();
                let st_bomb_src = AppState::initialize_with_full_auth_options(
                    Some(&tmp_bomb_src.path().join("vault")),
                    Some(&tmp_bomb_src.path().join("ws")),
                    None,
                    "server",
                    false,
                    false,
                    None,
                )
                .unwrap();
                let bomb_raw = vec![0u8; 33 * 1024 * 1024];
                let bomb_hash = vault_core::CasStore::hash_bytes(&bomb_raw);
                st_bomb_src.put_verified_blob(&bomb_hash, &bomb_raw).unwrap();
                let (bomb_zst, bomb_comp) = st_bomb_src
                    .read_raw_blob_on_disk(&bomb_hash)
                    .unwrap()
                    .unwrap();
                assert_eq!(bomb_comp, CompressionKind::Zstd);
                let mut zst_bomb_zip = Vec::new();
                {
                    let mut zw = ZipWriter::new(std::io::Cursor::new(&mut zst_bomb_zip));
                    let stored =
                        SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                    zw.start_file(format!("{bomb_hash}.zst"), stored).unwrap();
                    zw.write_all(&bomb_zst).unwrap();
                    zw.finish().unwrap();
                }
                let zb_resp = app2
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/blobs/upload-bundle")
                            .header(header::CONTENT_TYPE, "application/zip")
                            .body(Body::from(zst_bomb_zip))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(zb_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
                assert!(st2
                    .cas_snapshot()
                    .unwrap()
                    .locate_existing_blob(&bomb_hash)
                    .unwrap()
                    .is_none());
            }
        }
    }

    #[tokio::test]
    async fn catalog_endpoints_return_cache_control_no_store() {
        use axum::http::Request;
        use tempfile::TempDir;
        use tower::ServiceExt;

        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();

        let state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "server",
                false,
                false,
                None,
            )
            .unwrap(),
        );
        let app = build_router(state, None);

        for uri in [
            "/api/library",
            "/api/v2/assets",
            "/api/v2/categories",
            "/api/v2/references",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("GET")
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "unexpected status for {uri}");
            assert_eq!(
                resp.headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("no-store"),
                "expected cache-control: no-store for {uri}"
            );
        }
    }

    #[tokio::test]
    async fn metered_upload_handlers_record_upload_bytes_and_enforce_limit() {
        use axum::http::Request;
        use tempfile::TempDir;
        use tower::ServiceExt;

        let make_state = |tmp: &TempDir, name: &str| {
            let vault_root = tmp.path().join(format!("{name}_vault"));
            let workspace = tmp.path().join(format!("{name}_ws"));
            std::fs::create_dir_all(&workspace).unwrap();
            Arc::new(
                AppState::initialize_with_full_auth_options(
                    Some(&vault_root),
                    Some(&workspace),
                    None,
                    "server",
                    false,
                    false,
                    None,
                )
                .unwrap(),
            )
        };

        let tmp = TempDir::new().unwrap();

        // 1. PUT /api/v2/previews/glb/:source_hash records streamed bytes
        {
            let state = make_state(&tmp, "glb");
            let app = build_router(Arc::clone(&state), None);
            let source_hash = "a".repeat(64);
            let mut json_chunk = br#"{"asset":{"version":"2.0"}}"#.to_vec();
            json_chunk.resize(2048 - 20, b' ');
            let total_len = (12 + 8 + json_chunk.len()) as u32;
            let mut glb = Vec::with_capacity(total_len as usize);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&total_len.to_le_bytes());
            glb.extend_from_slice(&(json_chunk.len() as u32).to_le_bytes());
            glb.extend_from_slice(b"JSON");
            glb.extend_from_slice(&json_chunk);

            let resp = app
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri(format!("/api/v2/previews/glb/{source_hash}"))
                        .header(header::CONTENT_TYPE, "model/gltf-binary")
                        .body(Body::from(glb.clone()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                state.transfers.snapshot_with_jobs(&[]).upload_bytes_per_sec,
                (glb.len() as u64) / 2
            );
        }

        // 2. PUT /api/v2/chunks/:hash records streamed bytes
        {
            let state = make_state(&tmp, "chunk");
            let app = build_router(Arc::clone(&state), None);
            let payload = vec![0x5Au8; 4096];
            let chunk_hash = vault_core::CasStore::hash_bytes(&payload);
            let resp = app
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri(format!("/api/v2/chunks/{chunk_hash}"))
                        .header(header::CONTENT_TYPE, "application/octet-stream")
                        .body(Body::from(payload.clone()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                state.transfers.snapshot_with_jobs(&[]).upload_bytes_per_sec,
                (payload.len() as u64) / 2
            );
        }

        // 3. POST /api/v2/references/:id/images records streamed bytes
        {
            let state = make_state(&tmp, "ref");
            let app = build_router(Arc::clone(&state), None);
            let created = state
                .create_reference_v2(CreateReferenceRequest {
                    title: "Telemetry Ref".to_string(),
                    ..Default::default()
                })
                .unwrap();
            // Minimal valid PNG signature + padding (even byte length)
            let mut png = vec![
                0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I',
                b'H', b'D', b'R',
            ];
            png.resize(128, 0);
            let resp = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!(
                            "/api/v2/references/{}/images?fileName=test.png",
                            created.asset_id
                        ))
                        .header(header::CONTENT_TYPE, "image/png")
                        .body(Body::from(png.clone()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::CREATED);
            assert_eq!(
                state.transfers.snapshot_with_jobs(&[]).upload_bytes_per_sec,
                (png.len() as u64) / 2
            );
        }

        // 4. read_upload_body_metered rejects oversized payloads with 413
        {
            let hub = crate::transfer_telemetry::TransferTelemetryHub::new();
            let err = read_upload_body_metered(
                &HeaderMap::new(),
                Body::from(vec![1u8; 64]),
                &hub,
                32,
                "Test upload",
            )
            .await
            .unwrap_err();
            assert_eq!(err.status, StatusCode::PAYLOAD_TOO_LARGE);
            assert_eq!(err.error_code, Some("PAYLOAD_TOO_LARGE"));
            assert_eq!(hub.snapshot_with_jobs(&[]).upload_bytes_per_sec, 0);
        }

        // 5. read_upload_body_metered rejects Content-Length > max_bytes upfront before metering
        {
            let hub = crate::transfer_telemetry::TransferTelemetryHub::new();
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("64"));
            let err = read_upload_body_metered(
                &headers,
                Body::from(vec![1u8; 16]),
                &hub,
                32,
                "Test upload",
            )
            .await
            .unwrap_err();
            assert_eq!(err.status, StatusCode::PAYLOAD_TOO_LARGE);
            assert_eq!(err.error_code, Some("PAYLOAD_TOO_LARGE"));
            assert_eq!(hub.snapshot_with_jobs(&[]).upload_bytes_per_sec, 0);
        }
    }

    #[tokio::test]
    async fn put_blob_and_put_chunk_reject_forged_huge_raw_size_with_413() {
        use axum::http::Request;
        use tempfile::TempDir;
        use tower::ServiceExt;

        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();

        let state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "server",
                false,
                false,
                None,
            )
            .unwrap(),
        );
        let app = build_router(Arc::clone(&state), None);
        let fake_hash = "a".repeat(64);
        let sample = b"bomb-test ".repeat(64);
        let cas = state.cas_snapshot().unwrap();
        let stored = cas.put_bytes(&sample, Some("bomb.txt")).unwrap();
        assert_eq!(stored.compression, CompressionKind::Zstd);
        let (tiny_zst, _) = cas
            .read_raw_blob_on_disk(&stored.blake3_hash)
            .unwrap()
            .unwrap();

        // Forged u64::MAX X-Vault-Raw-Size on PUT /api/blobs/:hash must fail upfront with 413
        let blob_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/blobs/{fake_hash}"))
                    .header("x-vault-codec", "zstd")
                    .header("x-vault-raw-size", u64::MAX.to_string())
                    .body(Body::from(tiny_zst.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // Just over MAX_ZSTD_SINGLE_BLOB_RAW_BYTES (128 GiB + 1) also fails upfront with 413
        let blob_over_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/blobs/{fake_hash}"))
                    .header("x-vault-codec", "zstd")
                    .header(
                        "x-vault-raw-size",
                        (MAX_ZSTD_SINGLE_BLOB_RAW_BYTES + 1).to_string(),
                    )
                    .body(Body::from(tiny_zst.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_over_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // Forged u64::MAX X-Vault-Raw-Size on PUT /api/v2/chunks/:hash must fail upfront with 413
        let chunk_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/chunks/{fake_hash}"))
                    .header("x-vault-codec", "zstd")
                    .header("x-vault-raw-size", u64::MAX.to_string())
                    .body(Body::from(tiny_zst.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(chunk_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // Just over MAX_CHUNK_UPLOAD_BYTES (32 MiB + 1) also fails upfront with 413
        let chunk_over_resp = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/chunks/{fake_hash}"))
                    .header("x-vault-codec", "zstd")
                    .header("x-vault-raw-size", (MAX_CHUNK_UPLOAD_BYTES + 1).to_string())
                    .body(Body::from(tiny_zst))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(chunk_over_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
