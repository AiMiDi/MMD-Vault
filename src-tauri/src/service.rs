use crate::api_types::{
    AssetSyncRef, BlobCheckRequest, BlobCheckResponse, BlobPreviewGlbDto,
    CapabilitiesV2Response, ChunkCheckRequest, ChunkCheckResponse, CommitPreviewSourcesResponse,
    CommitVerifyV2Request, CompareVersionsRequest, CreateCommitV2HttpRequest, CreateRefV2Request,
    CreateVersionHttpRequest, DeleteCategoryHttpResponse, DeleteRefV2Response,
    DeleteThumbnailResponse, DeleteVariantResponse, DeleteVersionsV2HttpRequest,
    ExportReleaseHttpRequest, ExportReleaseResponse, FileDiffEntryDto, FileDiffSummaryDto,
    FileEntryDto, GcV2HttpRequest, GenerateCommitPreviewGlbRequest, GeneratePreviewGlbResponse,
    GenerateThumbnailsRequest, GenerateThumbnailsResponse, HealthResponse,
    ImportSavePointsResponse, LaunchExternalRequest, LaunchExternalResponse,
    MarkShadowSyncedRequest, MergePreviewV2Request, PartSlotRegistryResponse, PutBlobResponse,
    PutChunkResponse, RestoreVersionHttpRequest, ScanSummaryResponse, ScanWorkspaceRequest,
    SetAssetCategoriesHttpResponse, StorageCharacterBreakdownDto, StorageEstimateHttpRequest,
    StorageEstimateHttpResponse, StorageStatsHttpResponse, SyncAssemblySlotItem,
    SyncBranchCompositionItem, SyncBranchCompositionSlotItem, SyncCompositionsBundleResponse,
    SyncCompositionsRequest, SyncCompositionsResponse, SyncDependencyItem, TextureItemDto,
    UpdatePartSlotsRequest, UpdateVariantHttpRequest, UploadThumbnailResponse,
    VaultVerifyResponse, VerifyCommitAssemblyRequest, VersionBundleResponse,
};
use crate::auth_http::{
    AuthChangePasswordRequest, AuthLoginRequest, AuthRateLimiter, AuthRotateApiTokenResponse,
    AuthSetupRequest, AuthStatusResponse, RequestAuthKind,
};
use crate::defaults::{
    discover_default_settings, resolve_allow_lan_bypass, resolve_api_token,
    resolve_auth_enabled_override, resolve_bootstrap_auth_credentials,
};
use crate::image_meta::{content_type_for_path, probe_image_bytes, probe_image_file, sniff_content_type};
use crate::python_bridge::run_python_thumbnail;
use crate::security::validate_allowed_file_path;
use crate::v2_airef::{resolve_ai_ref_v2 as core_resolve_ai_ref_v2, ResolvedAiRefResponse};
use crate::v2_assemblies::{
    build_assembly_v2, cancel_job_v2, create_adaptation_v2, get_job_v2, list_jobs_v2,
    list_saved_assemblies_v2, resolve_assembly_v2, save_assembly_v2, verify_commit_assembly_v2,
    BuildAssemblyRequest, BuildAssemblyResponse, CreateAdaptationRequest, CreateAdaptationResponse,
    JobStatusDto, ResolveAssemblyRequest, ResolveAssemblyResponse, SaveAssemblyRequest,
    SaveAssemblyResponse,
};
use crate::v2_branch_compose::{
    delete_branch_composition_v2, execute_branch_sync_v2, list_branch_compositions_v2,
    mark_shadow_synced_v2, preview_branch_sync_v2, propagate_branch_sync_v2,
    try_auto_propagate_after_commit, try_mark_shadow_synced_on_commit,
    upsert_branch_composition_v2, BranchCompositionsListResponse, BranchSyncPreviewHttpResponse,
    BranchSyncResultHttpResponse, DeleteBranchCompositionResponse, ExecuteBranchSyncRequest,
    PreviewBranchSyncRequest, PropagateBranchSyncRequest, UpsertBranchCompositionResponse,
};
use crate::v2_downloads::{
    build_download_plan, build_restore_plan, ensure_commit_materialized,
    execute_download_plan_with_handles, execute_safe_restore, DownloadAndRestoreRegistry,
    DownloadPlanRequest, DownloadPlanResponse, ExecuteDownloadRequest, ExecuteDownloadResponse,
    ExecuteRestoreV2Request, ExecuteRestoreV2Response, ReadyDownloadArtifact, RestorePlanRequest,
    RestorePlanResponse,
};
use crate::v2_jobs::JobCancelRegistry;
use crate::v2_m4l::{
    analyze_commit_file_v2, preview_compatibility_v2, probe_mmd_analyzer_capabilities,
    CompatibilityPreviewRequest, CompatibilityPreviewResponse, FileAnalysisResponse,
};
use crate::v2_media::{
    get_audio_info_v2, get_media_tracks_v2, preview_audio_pairings_v2, save_media_tracks_v2,
    AudioInfoResponse, AudioPairingCandidateDto, MediaTracksResponse, PreviewAudioPairingsRequest,
    SaveMediaTracksRequest, SaveMediaTracksResponse,
};
use crate::v2_parts::{
    extract_part_v2, get_part_slots_v2, index_parts_v2, save_part_slots_v2, search_parts_v2,
    update_part_binding_v2, ExtractPartRequest, ExtractPartResponse, IndexPartsRequest,
    IndexPartsResponse, SearchPartsQuery,
};
use crate::v2_preview3d::{
    get_commit_preview_3d_v2, get_commit_preview_sources_v2, glb_record_to_dto, glb_record_to_meta,
    is_blob_present_in_cas, is_valid_blake3_hex, run_staged_blend_glb_export,
    select_primary_blend_vf, verify_glb_magic_file, Preview3dQuery, Preview3dResponse,
    StagedBlendExportInput,
};
use crate::v2_references::{
    commit_create_reference_version, commit_delete_reference_image, commit_new_reference_set,
    commit_restore_reference_version, commit_update_reference_version,
    commit_uploaded_reference_image, detect_reference_image_ext, filter_and_build_reference_list,
    hydrate_reference_dto, hydrate_reference_version_detail, list_reference_versions,
    sanitize_upload_image_name, snapshot_all_references, snapshot_reference_version_detail,
    snapshot_single_reference, stage_reference_source_images, CreateReferenceRequest,
    CreateReferenceVersionRequest, ListReferencesQuery, ReferenceListResponse, ReferenceSetDto,
    ReferenceTypeLabelsResponse, ReferenceVersionDetailDto, ReferenceVersionListResponse,
    RestoreReferenceVersionRequest, UpdateReferenceRequest, UpdateReferenceTypeLabelsRequest,
    UpdateReferenceVersionRequest,
};
use crate::v2_workspace_service::{
    build_workspace_summary_dto, check_sync_finalize_idempotent, collect_existing_chunked_layouts,
    collect_sync_prepare_db_snapshot, ensure_workspace_writable, execute_sync_prepare_disk_checks,
    handle_sync_finalize_preverified, is_workspace_write_enabled, map_copy_status_dto, map_shelf_dto,
    map_workspace_plan_dto, preverify_sync_finalize_files_with_existing, ApplyShelfHttpRequest,
    ApplyShelfHttpResponse, BindOrFetchWorkspaceHttpRequest, BindOrFetchWorkspaceHttpResponse,
    CreateShelfHttpRequest, FrozenWorkspacePlan, ShelfEntryDto, SyncFinalizeRequest,
    SyncFinalizeResponse, SyncPrepareRequest, SyncPrepareResponse, WorkspaceActionPlanHttpRequest,
    WorkspaceApplyHttpRequest, WorkspaceApplyHttpResponse, WorkspacePlanHttpResponse,
    WorkspacePlanRegistry, WorkspaceStatusHttpResponse, WorkspaceSubmitHttpRequest,
    WorkspaceSubmitHttpResponse, WorkspaceSummaryDto,
};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use scanner_pmx::launcher::{launch_external, ExternalApp};
use scanner_pmx::packager::{export_release_package as run_packager, PackageFileEntry, ReleasePackageRequest};
use scanner_pmx::pmx::{
    diff_pmx_with_texture_hashes, normalize_pmx_rel_path, parse_pmx_bytes, parse_pmx_summary_file,
    PmxDiffReport,
};
use scanner_pmx::savepoints::{discover_savepoints_in_dir, SavePointEntry};
use scanner_pmx::scanner::{scan_workspace as run_workspace_scan, FileRole as ScanFileRole, ScanConfig};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tempfile::TempDir;
use vault_core::{
    execute_commit_verify, execute_verify_targets, finalize_storage_stats_disk_usage,
    normalize_rel_path, stage_commit_v2_files, stage_version_files, AppSettings,
    ArchivedFileHandle, AssetGraphResponse, AssetRecord, BlobImageMetaRecord, CasStore,
    CommitManifestResponse,
    CommitVerifyMode, CommitVerifyReport, CreateCommitV2Input, CreateCommitV2Result,
    CreateVersionInput, FileRole, FileRoleCounts, LibraryTree, MergeCommitInput,
    MergeCommitResult, MergePreviewResponse, PmxQuickStats, PruneEmptyReport, RefKind, RefRecord,
    RestoreOptions, RestoreReport, SnapshotFileInput, SourceType, SyncReceiveVersionPayload,
    SyncReceiveVersionResult, UpdateVariantInput, VariantSummary, VaultEngine, VaultError, Version,
    VersionFile,
};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantDetailResponse {
    pub variant: VariantSummary,
    pub versions: Vec<Version>,
    pub current_files: Vec<FileEntryDto>,
    pub working_files: Vec<FileEntryDto>,
    pub save_points: Vec<SavePointEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionCompareResponse {
    pub from_version: Version,
    pub to_version: Version,
    pub pmx_diff: Option<PmxDiffReport>,
    pub file_diffs: Vec<FileDiffEntryDto>,
    pub summary: FileDiffSummaryDto,
}

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    pub error_code: Option<&'static str>,
    pub extra: Option<serde_json::Map<String, serde_json::Value>>,
}

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
            error_code: None,
            extra: None,
        }
    }

    pub fn bad_request_code(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
            error_code: Some(code),
            extra: None,
        }
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: msg.into(),
            error_code: Some("UNAUTHORIZED"),
            extra: None,
        }
    }

    pub fn cf_access_required(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: msg.into(),
            error_code: Some("CF_ACCESS_REQUIRED"),
            extra: None,
        }
    }

    pub fn auth_setup_required(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: msg.into(),
            error_code: Some("AUTH_SETUP_REQUIRED"),
            extra: None,
        }
    }

    pub fn too_many_requests(msg: impl Into<String>, retry_after_seconds: u64) -> Self {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "retryAfterSeconds".to_string(),
            serde_json::json!(retry_after_seconds),
        );
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            message: msg.into(),
            error_code: Some("RATE_LIMITED"),
            extra: Some(extra),
        }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
            error_code: Some("NOT_FOUND"),
            extra: None,
        }
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: msg.into(),
            error_code: Some("FORBIDDEN"),
            extra: None,
        }
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: msg.into(),
            error_code: Some("CONFLICT"),
            extra: None,
        }
    }

    pub fn conflict_code(
        code: &'static str,
        msg: impl Into<String>,
        extra: Option<serde_json::Map<String, serde_json::Value>>,
    ) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: msg.into(),
            error_code: Some(code),
            extra,
        }
    }

    pub fn path_collision(collisions: Vec<String>) -> Self {
        let mut extra = serde_json::Map::new();
        extra.insert("collisions".to_string(), serde_json::json!(collisions));
        Self {
            status: StatusCode::CONFLICT,
            message: format!("PATH_COLLISION: {}", collisions.join(", ")),
            error_code: Some("PATH_COLLISION"),
            extra: Some(extra),
        }
    }

    pub fn missing_dependency(missing: Vec<String>) -> Self {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "missingDependencies".to_string(),
            serde_json::json!(missing),
        );
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: format!("MISSING_DEPENDENCY: {}", missing.join(", ")),
            error_code: Some("MISSING_DEPENDENCY"),
            extra: Some(extra),
        }
    }

    pub fn workspace_read_only(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: msg.into(),
            error_code: Some("WORKSPACE_READ_ONLY"),
            extra: None,
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
            error_code: Some("INTERNAL_ERROR"),
            extra: None,
        }
    }
}

impl From<VaultError> for ApiError {
    fn from(err: VaultError) -> Self {
        match err {
            VaultError::NotFound(m) => Self::not_found(m),
            VaultError::BlobMissing { hash, .. } => {
                Self::not_found(format!("Blob not found: {hash}"))
            }
            VaultError::InvalidArgument(m) => Self::bad_request(m),
            VaultError::IntegrityMismatch { hash, actual } => {
                Self::bad_request(format!("BLAKE3 mismatch: expected {hash}, got {actual}"))
            }
            VaultError::Conflict(m) => Self::conflict(m),
            VaultError::HeadMoved {
                expected_head_id,
                actual_head_id,
            } => {
                let mut extra = serde_json::Map::new();
                extra.insert(
                    "expectedHeadId".to_string(),
                    serde_json::json!(expected_head_id),
                );
                extra.insert(
                    "actualHeadId".to_string(),
                    serde_json::json!(actual_head_id),
                );
                Self {
                    status: StatusCode::CONFLICT,
                    message: format!(
                        "分支头已更新 (expected={expected_head_id:?}, actual={actual_head_id:?})，请刷新最新头或从当前基线另开分支"
                    ),
                    error_code: Some("HEAD_MOVED"),
                    extra: Some(extra),
                }
            }
            VaultError::ProtectedRef(m) => Self {
                status: StatusCode::CONFLICT,
                message: m,
                error_code: Some("PROTECTED_REF"),
                extra: None,
            },
            VaultError::MergeConflict { count, details } => {
                let mut extra = serde_json::Map::new();
                extra.insert("conflicts".to_string(), serde_json::json!(details));
                Self {
                    status: StatusCode::CONFLICT,
                    message: format!("存在 {count} 处未解决的合并冲突，请先逐项选择来源"),
                    error_code: Some("MERGE_CONFLICT"),
                    extra: Some(extra),
                }
            }
            VaultError::PathCollision { collisions } => Self::path_collision(collisions),
            VaultError::MissingDependency { missing } => Self::missing_dependency(missing),
            VaultError::CorruptChunk { hash, reason } => Self {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                message: format!("CORRUPT_CHUNK ({hash}): {reason}"),
                error_code: Some("CORRUPT_CHUNK"),
                extra: None,
            },
            VaultError::UnsupportedFormat(m) => Self {
                status: StatusCode::BAD_REQUEST,
                message: m,
                error_code: Some("UNSUPPORTED_FORMAT"),
                extra: None,
            },
            VaultError::WorkspaceReadOnly(m) => Self::workspace_read_only(m),
            VaultError::WorkspaceOverlap(m) => Self {
                status: StatusCode::CONFLICT,
                message: m,
                error_code: Some("WORKSPACE_OVERLAP"),
                extra: None,
            },
            VaultError::ReleaseBlocked { reasons } => {
                let mut extra = serde_json::Map::new();
                extra.insert("blockingReasons".to_string(), serde_json::json!(reasons));
                Self {
                    status: StatusCode::CONFLICT,
                    message: format!("RELEASE_BLOCKED: {}", reasons.join("; ")),
                    error_code: Some("RELEASE_BLOCKED"),
                    extra: Some(extra),
                }
            }
            VaultError::ProtectedVersion { details } => {
                let mut extra = serde_json::Map::new();
                extra.insert("protectedDetails".to_string(), serde_json::json!(details));
                Self {
                    status: StatusCode::CONFLICT,
                    message: format!("所选版本包含受保护节点，无法删除：{}", details.join("；")),
                    error_code: Some("PROTECTED_VERSION"),
                    extra: Some(extra),
                }
            }
            VaultError::PathViolation(m) => Self::forbidden(m),
            other => Self::internal(other.to_string()),
        }
    }
}

impl From<scanner_pmx::ScannerPmxError> for ApiError {
    fn from(err: scanner_pmx::ScannerPmxError) -> Self {
        match err {
            scanner_pmx::ScannerPmxError::NotFound(p) => {
                Self::not_found(format!("Not found: {}", p.display()))
            }
            scanner_pmx::ScannerPmxError::UnsupportedFormat(m) => Self {
                status: StatusCode::BAD_REQUEST,
                message: m,
                error_code: Some("UNSUPPORTED_FORMAT"),
                extra: None,
            },
            scanner_pmx::ScannerPmxError::InvalidPmx(m)
            | scanner_pmx::ScannerPmxError::UnsupportedPmx(m)
            | scanner_pmx::ScannerPmxError::InvalidWav(m)
            | scanner_pmx::ScannerPmxError::Assembly(m)
            | scanner_pmx::ScannerPmxError::Launch(m)
            | scanner_pmx::ScannerPmxError::Package(m) => Self::bad_request(m),
            other => Self::internal(other.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut obj = serde_json::Map::new();
        obj.insert("error".to_string(), serde_json::json!(self.message));
        obj.insert("message".to_string(), serde_json::json!(self.message));
        obj.insert("status".to_string(), serde_json::json!(self.status.as_u16()));
        if let Some(code) = self.error_code {
            obj.insert("errorCode".to_string(), serde_json::json!(code));
        }
        if let Some(extra) = self.extra {
            for (k, v) in extra {
                obj.insert(k, v);
            }
        }
        (self.status, Json(serde_json::Value::Object(obj))).into_response()
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

pub struct V2SyncBundle {
    pub asset_id: String,
    pub branch_name: String,
    pub parent_commit_ids: Vec<String>,
    pub total_files: u64,
    pub prepare_files: Vec<serde_json::Value>,
    pub finalize_payload: serde_json::Value,
    pub chunked_file_hashes: HashSet<String>,
    pub chunk_raw_sizes: HashMap<String, u64>,
    pub file_raw_sizes: HashMap<String, u64>,
    pub label_by_hash: HashMap<String, String>,
}

const UPLOAD_PIN_TTL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone)]
struct AuthCache {
    has_password_account: bool,
    db_api_token_hash: Option<String>,
    active_sessions: Vec<(String, String, chrono::DateTime<chrono::Utc>)>,
}

struct UploadPinMap {
    pins: HashMap<String, Instant>,
    last_prune: Instant,
}

impl UploadPinMap {
    fn new() -> Self {
        Self {
            pins: HashMap::new(),
            last_prune: Instant::now(),
        }
    }

    fn maybe_prune(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_prune);
        if elapsed >= Duration::from_secs(5)
            || (self.pins.len() > 8192 && elapsed >= Duration::from_secs(1))
        {
            self.pins.retain(|_, exp| *exp > now);
            self.last_prune = now;
        }
    }
}

pub struct AppState {
    engine: Mutex<VaultEngine>,
    /// Lock-free / read-mostly handle to the Content-Addressed Store so heavy BLAKE3 hashing,
    /// Zstd compression/decompression, and NAS disk I/O NEVER contend with `engine` SQLite queries!
    cas: RwLock<CasStore>,
    /// Lock-free in-memory auth cache invalidated on every auth mutation / vault switch so
    /// hot `/api/*` requests never contend on `Mutex<VaultEngine>`.
    auth_cache: RwLock<Option<AuthCache>>,
    /// Coordinates lock-free CAS uploads/staging (shared `.read()`) against physical blob/chunk
    /// reclamation in delete/GC (exclusive `.write()`). Lock order: ALWAYS acquire `storage_io_gate`
    /// BEFORE `self.engine` to remain strictly deadlock-free.
    storage_io_gate: RwLock<()>,
    /// Short-TTL hash pins protecting blobs/chunks across multi-request upload flows
    /// (`check_blobs`/`check_chunks`/`sync_prepare`/`put_blob`/`put_chunk` -> `receive_version`/`sync_finalize`).
    recent_upload_pins: Mutex<UploadPinMap>,
    settings: Mutex<AppSettings>,
    defaults: AppSettings,
    api_token: Option<String>,
    enforce_auth: bool,
    allow_lan_bypass: bool,
    auth_limiter: AuthRateLimiter,
    runtime_mode: String,
    v2_registry: DownloadAndRestoreRegistry,
    workspace_plans: WorkspacePlanRegistry,
    job_cancel: JobCancelRegistry,
    pub(crate) mirror_runtime: Arc<crate::v2_mirror::EdgeMirrorRuntime>,
    pub transfers: Arc<crate::transfer_telemetry::TransferTelemetryHub>,
    /// Per-origin remote `mv_session` cookies (desktop mode, persisted atomically).
    remote_sessions: RwLock<HashMap<String, String>>,
    /// Actual bound local HTTP server port (0 until bound; defaults to `DEFAULT_API_PORT`).
    actual_http_port: std::sync::atomic::AtomicU16,
}

impl AppState {
    pub fn initialize(
        vault_root_override: Option<&Path>,
        workspace_root_override: Option<&Path>,
    ) -> Result<Self, ApiError> {
        let mode = if Path::new("/.dockerenv").exists() {
            "docker"
        } else {
            "server"
        };
        Self::initialize_with_options(
            vault_root_override,
            workspace_root_override,
            resolve_api_token(),
            mode,
        )
    }

    pub fn initialize_with_options(
        vault_root_override: Option<&Path>,
        workspace_root_override: Option<&Path>,
        api_token: Option<String>,
        runtime_mode: &str,
    ) -> Result<Self, ApiError> {
        let enforce_auth = resolve_auth_enabled_override().unwrap_or(false);
        Self::initialize_with_auth_options(
            vault_root_override,
            workspace_root_override,
            api_token,
            runtime_mode,
            enforce_auth,
            resolve_bootstrap_auth_credentials(),
        )
    }

    pub fn initialize_with_auth_options(
        vault_root_override: Option<&Path>,
        workspace_root_override: Option<&Path>,
        api_token: Option<String>,
        runtime_mode: &str,
        enforce_auth: bool,
        bootstrap_admin: Option<(String, String)>,
    ) -> Result<Self, ApiError> {
        Self::initialize_with_full_auth_options(
            vault_root_override,
            workspace_root_override,
            api_token,
            runtime_mode,
            enforce_auth,
            resolve_allow_lan_bypass(),
            bootstrap_admin,
        )
    }

    pub fn initialize_with_full_auth_options(
        vault_root_override: Option<&Path>,
        workspace_root_override: Option<&Path>,
        api_token: Option<String>,
        runtime_mode: &str,
        enforce_auth: bool,
        allow_lan_bypass: bool,
        bootstrap_admin: Option<(String, String)>,
    ) -> Result<Self, ApiError> {
        let defaults = discover_default_settings(vault_root_override, workspace_root_override);
        let engine = VaultEngine::open(&defaults.vault_root)?;
        let mut settings = engine.db().load_app_settings(&defaults)?;

        // Always keep vault_root anchored to the actually opened engine directory so
        // copied `.vault` folders opened via bootstrap.json never display stale DB paths.
        if let Some(vr) = vault_root_override {
            settings.vault_root = vr.to_string_lossy().to_string();
        } else {
            settings.vault_root = defaults.vault_root.clone();
        }
        if let Some(wr) = workspace_root_override {
            settings.workspace_root = wr.to_string_lossy().to_string();
        }
        // Persist seeded defaults on first run so settings DB is immediately populated.
        engine.db().save_app_settings(&settings)?;

        if let Some((user, pass)) = bootstrap_admin {
            engine.db().set_auth_admin(&user, &pass)?;
            let _ = engine.db().revoke_all_auth_sessions(None);
            tracing::info!(
                "Bootstrapped/reset admin account '{}' from environment credentials",
                user
            );
        }

        let clean_token = api_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        let initial_remote_sessions = if runtime_mode == "desktop" {
            crate::defaults::load_remote_sessions()
        } else {
            HashMap::new()
        };

        let cas = engine.cas().clone();
        Ok(Self {
            engine: Mutex::new(engine),
            cas: RwLock::new(cas),
            auth_cache: RwLock::new(None),
            storage_io_gate: RwLock::new(()),
            recent_upload_pins: Mutex::new(UploadPinMap::new()),
            settings: Mutex::new(settings),
            defaults,
            api_token: clean_token,
            enforce_auth,
            allow_lan_bypass,
            auth_limiter: AuthRateLimiter::default(),
            runtime_mode: runtime_mode.to_string(),
            v2_registry: DownloadAndRestoreRegistry::default(),
            workspace_plans: WorkspacePlanRegistry::default(),
            job_cancel: JobCancelRegistry::default(),
            mirror_runtime: Arc::new(crate::v2_mirror::EdgeMirrorRuntime::new()),
            transfers: Arc::new(crate::transfer_telemetry::TransferTelemetryHub::new()),
            remote_sessions: RwLock::new(initial_remote_sessions),
            actual_http_port: std::sync::atomic::AtomicU16::new(0),
        })
    }

    pub fn set_actual_http_port(&self, port: u16) {
        self.actual_http_port
            .store(port, std::sync::atomic::Ordering::Release);
    }

    pub fn actual_http_port(&self) -> u16 {
        let port = self
            .actual_http_port
            .load(std::sync::atomic::Ordering::Acquire);
        if port == 0 {
            crate::http_server::DEFAULT_API_PORT
        } else {
            port
        }
    }

    fn verify_any_api_token(
        &self,
        db: &vault_core::VaultDb,
        candidate: &str,
    ) -> Result<bool, ApiError> {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        if let Some(env_tok) = self.api_token.as_deref() {
            if vault_core::constant_time_eq(trimmed.as_bytes(), env_tok.as_bytes()) {
                return Ok(true);
            }
        }
        Ok(db.verify_db_api_token(trimmed)?)
    }

    fn compute_auth_status_with_db(
        &self,
        db: &vault_core::VaultDb,
        session_cookie: Option<&str>,
        api_token: Option<&str>,
        is_direct_lan: bool,
    ) -> Result<AuthStatusResponse, ApiError> {
        let admin = db.get_auth_admin()?;
        let has_password_account = admin.is_some();
        let has_env_api_token = self.api_token.is_some();
        let db_api_token_info = db.get_db_api_token_info()?;
        let has_db_api_token = db_api_token_info.is_some();
        let has_api_token = has_env_api_token || has_db_api_token;
        let auth_required = self.enforce_auth || has_password_account || has_api_token;
        let needs_setup = self.enforce_auth && !has_password_account;
        let active_sessions = db.list_active_auth_sessions()?.len();
        let lan_bypass = self.allow_lan_bypass && is_direct_lan;

        let (authenticated, auth_method, active_username) = if !auth_required {
            (
                true,
                "open".to_string(),
                admin.as_ref().map(|a| a.username.clone()),
            )
        } else if let Some(tok) = api_token {
            if self.verify_any_api_token(db, tok)? {
                (
                    true,
                    "api_token".to_string(),
                    admin.as_ref().map(|a| a.username.clone()),
                )
            } else if let Some(cookie_tok) = session_cookie {
                if let Some(sess) = db.verify_auth_session(cookie_tok)? {
                    (true, "session".to_string(), Some(sess.username))
                } else if lan_bypass {
                    (
                        true,
                        "lan_bypass".to_string(),
                        admin.as_ref().map(|a| a.username.clone()),
                    )
                } else {
                    (false, "none".to_string(), None)
                }
            } else if lan_bypass {
                (
                    true,
                    "lan_bypass".to_string(),
                    admin.as_ref().map(|a| a.username.clone()),
                )
            } else {
                (false, "none".to_string(), None)
            }
        } else if let Some(cookie_tok) = session_cookie {
            if let Some(sess) = db.verify_auth_session(cookie_tok)? {
                (true, "session".to_string(), Some(sess.username))
            } else if lan_bypass {
                (
                    true,
                    "lan_bypass".to_string(),
                    admin.as_ref().map(|a| a.username.clone()),
                )
            } else {
                (false, "none".to_string(), None)
            }
        } else if lan_bypass {
            (
                true,
                "lan_bypass".to_string(),
                admin.as_ref().map(|a| a.username.clone()),
            )
        } else {
            (false, "none".to_string(), None)
        };

        Ok(AuthStatusResponse {
            auth_required,
            authenticated,
            auth_method,
            lan_bypass,
            needs_setup,
            setup_requires_api_token: needs_setup && has_env_api_token,
            username: if authenticated { active_username } else { None },
            has_password_account,
            has_api_token,
            has_env_api_token,
            has_db_api_token,
            db_api_token_prefix: if authenticated {
                db_api_token_info.map(|r| r.prefix)
            } else {
                None
            },
            active_sessions: if authenticated { active_sessions } else { 0 },
            mode: self.runtime_mode.clone(),
        })
    }

    pub fn get_auth_status(
        &self,
        session_cookie: Option<&str>,
        api_token: Option<&str>,
        is_direct_lan: bool,
    ) -> Result<AuthStatusResponse, ApiError> {
        let engine = self.lock_engine()?;
        self.compute_auth_status_with_db(engine.db(), session_cookie, api_token, is_direct_lan)
    }

    fn invalidate_auth_cache(&self) {
        let mut guard = self.auth_cache.write().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    fn build_auth_cache_from_db(db: &vault_core::VaultDb) -> Result<AuthCache, ApiError> {
        let has_password_account = db.has_auth_admin()?;
        let db_api_token_hash = db.get_db_api_token_info()?.map(|r| r.token_hash);
        let active_sessions = db
            .list_active_auth_sessions()?
            .into_iter()
            .filter_map(|s| {
                let expires = chrono::DateTime::parse_from_rfc3339(&s.expires_at)
                    .ok()?
                    .with_timezone(&chrono::Utc);
                Some((s.token_hash, s.username, expires))
            })
            .collect();
        Ok(AuthCache {
            has_password_account,
            db_api_token_hash,
            active_sessions,
        })
    }

    fn evaluate_auth_with_cache(
        &self,
        cache: &AuthCache,
        session_cookie: Option<&str>,
        api_token: Option<&str>,
        is_direct_lan: bool,
    ) -> Result<RequestAuthKind, ApiError> {
        let auth_required = self.enforce_auth
            || cache.has_password_account
            || self.api_token.is_some()
            || cache.db_api_token_hash.is_some();
        if !auth_required {
            return Ok(RequestAuthKind::Open);
        }
        if let Some(tok) = api_token {
            let trimmed = tok.trim();
            if !trimmed.is_empty() {
                if let Some(env_tok) = self.api_token.as_deref() {
                    if vault_core::constant_time_eq(trimmed.as_bytes(), env_tok.as_bytes()) {
                        return Ok(RequestAuthKind::ApiToken);
                    }
                }
                if let Some(db_hash) = cache.db_api_token_hash.as_deref() {
                    let cand_hash = vault_core::auth::hash_secret_token(trimmed);
                    if vault_core::constant_time_eq(cand_hash.as_bytes(), db_hash.as_bytes()) {
                        return Ok(RequestAuthKind::ApiToken);
                    }
                }
            }
        }
        if let Some(cookie_tok) = session_cookie {
            let clean = cookie_tok.trim();
            if clean.len() >= 32 {
                let target_hash = vault_core::auth::hash_secret_token(clean);
                let now = chrono::Utc::now();
                for (sess_hash, username, expires_at) in &cache.active_sessions {
                    if *expires_at > now
                        && vault_core::constant_time_eq(
                            sess_hash.as_bytes(),
                            target_hash.as_bytes(),
                        )
                    {
                        return Ok(RequestAuthKind::Session(username.clone()));
                    }
                }
            }
        }
        if self.allow_lan_bypass && is_direct_lan {
            return Ok(RequestAuthKind::LanBypass);
        }
        if self.enforce_auth && !cache.has_password_account {
            return Err(ApiError::auth_setup_required(
                "服务尚未初始化管理员账号，请先完成首次安全设置",
            ));
        }
        Err(ApiError::unauthorized("请先登录后访问 Model Vault"))
    }

    /// Lock-free hot path for `vault_auth_middleware`: returns `Some(...)` when `AuthCache`
    /// is warm (zero `Mutex<VaultEngine>` lock, zero `spawn_blocking` hop), or `None` on cold cache.
    pub fn try_authorize_request_cached(
        &self,
        session_cookie: Option<&str>,
        api_token: Option<&str>,
        is_direct_lan: bool,
    ) -> Option<Result<RequestAuthKind, ApiError>> {
        let guard = self.auth_cache.read().unwrap_or_else(|e| e.into_inner());
        let cache = guard.as_ref()?;
        Some(self.evaluate_auth_with_cache(cache, session_cookie, api_token, is_direct_lan))
    }

    pub fn authorize_request(
        &self,
        session_cookie: Option<&str>,
        api_token: Option<&str>,
        is_direct_lan: bool,
    ) -> Result<RequestAuthKind, ApiError> {
        if let Some(res) =
            self.try_authorize_request_cached(session_cookie, api_token, is_direct_lan)
        {
            return res;
        }
        // Populate `auth_cache` while holding `self.engine` (same lock order `engine -> auth_cache`
        // as every auth invalidation site) so concurrent logout/rotate/setup can never be overwritten
        // by a stale pre-mutation snapshot.
        let cache = {
            let engine = self.lock_engine()?;
            if let Some(res) =
                self.try_authorize_request_cached(session_cookie, api_token, is_direct_lan)
            {
                return res;
            }
            let built = Self::build_auth_cache_from_db(engine.db())?;
            let mut guard = self.auth_cache.write().unwrap_or_else(|e| e.into_inner());
            *guard = Some(built.clone());
            built
        };
        self.evaluate_auth_with_cache(&cache, session_cookie, api_token, is_direct_lan)
    }

    pub fn setup_admin_account(
        &self,
        req: AuthSetupRequest,
        user_agent: &str,
    ) -> Result<(String, AuthStatusResponse), ApiError> {
        let engine = self.lock_engine()?;
        let db = engine.db();
        if db.has_auth_admin()? {
            return Err(ApiError::conflict(
                "管理员账号已初始化，无法重复创建；如需修改请先登录",
            ));
        }
        if let Some(env_tok) = self.api_token.as_deref() {
            let provided = req.api_token.as_deref().unwrap_or("").trim();
            if !vault_core::constant_time_eq(provided.as_bytes(), env_tok.as_bytes()) {
                return Err(ApiError::unauthorized(
                    "当前实例已配置 MODEL_VAULT_API_TOKEN，初始化管理员账号时需填写该 Token 进行核验",
                ));
            }
        }
        let admin = db.set_auth_admin(&req.username, &req.password)?;
        let (raw_session, _) = db.create_auth_session(&admin.username, user_agent, req.remember_me)?;
        self.invalidate_auth_cache();
        let status = self.compute_auth_status_with_db(db, Some(&raw_session), None, false)?;
        Ok((raw_session, status))
    }

    pub fn login_with_credentials(
        &self,
        req: AuthLoginRequest,
        client_key: &str,
        user_agent: &str,
    ) -> Result<(String, AuthStatusResponse), ApiError> {
        if let Some(wait_secs) = self.auth_limiter.check_locked(client_key) {
            return Err(ApiError::too_many_requests(
                format!("登录失败次数过多，请在 {wait_secs} 秒后重试"),
                wait_secs,
            ));
        }

        let engine = self.lock_engine()?;
        let db = engine.db();

        if let Some(raw_tok) = req
            .api_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if self.verify_any_api_token(db, raw_tok)? {
                self.auth_limiter.record_success(client_key);
                let username = db
                    .get_auth_admin()?
                    .map(|a| a.username)
                    .unwrap_or_else(|| "admin".to_string());
                let (raw_session, _) =
                    db.create_auth_session(&username, user_agent, req.remember_me)?;
                self.invalidate_auth_cache();
                let status =
                    self.compute_auth_status_with_db(db, Some(&raw_session), None, false)?;
                return Ok((raw_session, status));
            }
            if let Some(lock_secs) = self.auth_limiter.record_failure(client_key) {
                return Err(ApiError::too_many_requests(
                    format!("API Token 连续校验失败次数过多，已锁定 {lock_secs} 秒"),
                    lock_secs,
                ));
            }
            return Err(ApiError::unauthorized("API Token 无效"));
        }

        let username = req.username.as_deref().unwrap_or("").trim();
        let password = req.password.as_deref().unwrap_or("");
        if username.is_empty() || password.is_empty() {
            return Err(ApiError::bad_request("请输入用户名和密码"));
        }

        if let Some(admin) = db.verify_admin_credentials(username, password)? {
            self.auth_limiter.record_success(client_key);
            let (raw_session, _) =
                db.create_auth_session(&admin.username, user_agent, req.remember_me)?;
            self.invalidate_auth_cache();
            let status = self.compute_auth_status_with_db(db, Some(&raw_session), None, false)?;
            return Ok((raw_session, status));
        }

        if let Some(lock_secs) = self.auth_limiter.record_failure(client_key) {
            return Err(ApiError::too_many_requests(
                format!("连续登录失败次数过多，已临时锁定 {lock_secs} 秒"),
                lock_secs,
            ));
        }
        Err(ApiError::unauthorized("用户名或密码错误"))
    }

    pub fn logout_session(
        &self,
        session_cookie: Option<&str>,
    ) -> Result<AuthStatusResponse, ApiError> {
        let engine = self.lock_engine()?;
        let db = engine.db();
        if let Some(tok) = session_cookie {
            let _ = db.revoke_auth_session(tok)?;
        }
        self.invalidate_auth_cache();
        self.compute_auth_status_with_db(db, None, None, false)
    }

    pub fn change_admin_password(
        &self,
        req: AuthChangePasswordRequest,
        _session_cookie: Option<&str>,
        user_agent: &str,
    ) -> Result<(Option<String>, AuthStatusResponse), ApiError> {
        let engine = self.lock_engine()?;
        let db = engine.db();
        let existing = db.get_auth_admin()?;
        let target_username = match (&existing, req.new_username.as_deref().map(str::trim)) {
            (_, Some(u)) if !u.is_empty() => u.to_string(),
            (Some(admin), _) => admin.username.clone(),
            (None, _) => "admin".to_string(),
        };

        if let Some(admin) = existing {
            let current = req.current_password.as_deref().unwrap_or("");
            if current.is_empty() {
                return Err(ApiError::bad_request("请输入当前密码"));
            }
            if db.verify_admin_credentials(&admin.username, current)?.is_none() {
                return Err(ApiError::unauthorized("当前密码不正确"));
            }
        }

        let updated = db.set_auth_admin(&target_username, &req.new_password)?;
        let _ = db.revoke_all_auth_sessions(None)?;
        let (new_session, _) = db.create_auth_session(&updated.username, user_agent, true)?;
        self.invalidate_auth_cache();
        let status = self.compute_auth_status_with_db(db, Some(&new_session), None, false)?;
        Ok((Some(new_session), status))
    }

    pub fn rotate_db_api_token(&self) -> Result<AuthRotateApiTokenResponse, ApiError> {
        let engine = self.lock_engine()?;
        let (raw_token, rec) = engine.db().rotate_db_api_token()?;
        self.invalidate_auth_cache();
        Ok(AuthRotateApiTokenResponse {
            token: raw_token,
            prefix: rec.prefix,
            created_at: rec.created_at,
            has_env_api_token: self.api_token.is_some(),
        })
    }

    pub fn revoke_db_api_token(
        &self,
        session_cookie: Option<&str>,
        is_direct_lan: bool,
    ) -> Result<AuthStatusResponse, ApiError> {
        let engine = self.lock_engine()?;
        engine.db().revoke_db_api_token()?;
        self.invalidate_auth_cache();
        self.compute_auth_status_with_db(engine.db(), session_cookie, None, is_direct_lan)
    }

    pub fn revoke_other_sessions(
        &self,
        session_cookie: Option<&str>,
        is_direct_lan: bool,
    ) -> Result<(usize, AuthStatusResponse), ApiError> {
        let engine = self.lock_engine()?;
        let revoked = engine.db().revoke_all_auth_sessions(session_cookie)?;
        self.invalidate_auth_cache();
        let status =
            self.compute_auth_status_with_db(engine.db(), session_cookie, None, is_direct_lan)?;
        Ok((revoked, status))
    }

    pub(crate) fn acquire_storage_read(&self) -> Result<std::sync::RwLockReadGuard<'_, ()>, ApiError> {
        self.storage_io_gate
            .read()
            .map_err(|_| ApiError::internal("Storage IO gate RwLock poisoned"))
    }

    pub(crate) fn acquire_storage_write(&self) -> Result<std::sync::RwLockWriteGuard<'_, ()>, ApiError> {
        self.storage_io_gate
            .write()
            .map_err(|_| ApiError::internal("Storage IO gate RwLock poisoned"))
    }

    pub(crate) fn pin_cas_hashes<I, S>(&self, hashes: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if let Ok(mut state) = self.recent_upload_pins.lock() {
            let now = Instant::now();
            state.maybe_prune(now);
            let expires = now + UPLOAD_PIN_TTL;
            for h in hashes {
                let clean = h.as_ref().trim().to_ascii_lowercase();
                if !clean.is_empty() {
                    state.pins.insert(clean, expires);
                }
            }
        }
    }

    pub(crate) fn pin_upload_hashes<I, S>(&self, hashes: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.pin_cas_hashes(hashes);
    }

    pub(crate) fn unpin_cas_hashes<I, S>(&self, hashes: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if let Ok(mut state) = self.recent_upload_pins.lock() {
            let now = Instant::now();
            state.maybe_prune(now);
            for h in hashes {
                let clean = h.as_ref().trim().to_ascii_lowercase();
                if !clean.is_empty() {
                    state.pins.remove(&clean);
                }
            }
        }
    }

    pub(crate) fn active_pinned_hashes(&self) -> HashSet<String> {
        if let Ok(mut state) = self.recent_upload_pins.lock() {
            let now = Instant::now();
            state.pins.retain(|_, exp| *exp > now);
            state.last_prune = now;
            state.pins.keys().cloned().collect()
        } else {
            HashSet::new()
        }
    }

    pub fn cas_snapshot(&self) -> Result<CasStore, ApiError> {
        self.cas
            .read()
            .map(|guard| guard.clone())
            .map_err(|_| ApiError::internal("CasStore RwLock poisoned"))
    }

    pub fn api_token(&self) -> Option<&str> {
        self.api_token.as_deref()
    }

    pub fn runtime_mode(&self) -> &str {
        &self.runtime_mode
    }

    pub fn live_transfer_status(&self) -> crate::transfer_telemetry::LiveTransferStatus {
        let jobs = self
            .lock_engine()
            .ok()
            .and_then(|eng| eng.db().list_jobs(30).ok())
            .unwrap_or_default();
        self.transfers.snapshot_with_jobs(&jobs)
    }

    pub fn health(&self) -> Result<HealthResponse, ApiError> {
        let settings = self.lock_settings()?;
        Ok(HealthResponse {
            ok: true,
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            mode: self.runtime_mode.clone(),
            can_launch_desktop_apps: cfg!(windows),
            auth_required: self.api_token.is_some(),
            vault_root: settings.vault_root.clone(),
            workspace_root: settings.workspace_root.clone(),
            build_commit: crate::desktop_updater::current_build_commit_short(),
            build_commit_full: crate::desktop_updater::current_build_commit_full().to_string(),
            build_time: crate::desktop_updater::current_build_time().to_string(),
        })
    }

    pub fn get_library_tree(&self) -> Result<LibraryTree, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.get_library_tree()?)
    }

    pub fn scan_workspace(&self, req: ScanWorkspaceRequest) -> Result<ScanSummaryResponse, ApiError> {
        let started = Instant::now();
        let workspace_root = {
            let settings = self.lock_settings()?;
            req.workspace_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| settings.workspace_root.clone())
        };

        let root_path = PathBuf::from(&workspace_root);
        if !root_path.is_dir() {
            return Err(ApiError::bad_request(format!(
                "Workspace directory does not exist: {workspace_root}"
            )));
        }

        // 100% READ-ONLY scan via scanner-pmx
        let scan_res = run_workspace_scan(&root_path, &ScanConfig::default())?;

        let engine = self.lock_engine()?;
        let db = engine.db();
        let existing_dirs: HashSet<String> = db
            .list_variants()?
            .into_iter()
            .map(|v| normalize_dir_key(Path::new(&v.work_dir)))
            .collect();

        let mut new_variants: u64 = 0;
        let mut updated_variants: u64 = 0;

        for (char_idx, ch) in scan_res.characters.iter().enumerate() {
            let first_cover = ch
                .skins
                .iter()
                .flat_map(|s| s.variants.iter())
                .find_map(|v| v.thumbnail_path.as_ref())
                .map(|p| p.to_string_lossy().to_string());

            let ch_rec = db.upsert_character(
                &ch.name,
                Some(char_idx as i64),
                None,
                first_cover.as_deref(),
            )?;

            for (skin_idx, sk) in ch.skins.iter().enumerate() {
                let sk_rec = db.upsert_skin(&ch_rec.id, &sk.name, None, Some(skin_idx as i64))?;

                for sv in &sk.variants {
                    let work_dir_str = sv.work_dir.to_string_lossy().to_string();
                    let is_existing = existing_dirs.contains(&normalize_dir_key(&sv.work_dir));
                    if is_existing {
                        updated_variants += 1;
                    } else {
                        new_variants += 1;
                    }

                    let mut counts = FileRoleCounts::default();
                    for f in &sv.files {
                        counts.increment(map_scan_role(f.role));
                    }

                    let pmx_stats = sv.pmx_stats.as_ref().map(map_pmx_stats);
                    let thumb_str = sv
                        .thumbnail_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().to_string());

                    db.upsert_variant(
                        &sk_rec.id,
                        &sv.name,
                        &work_dir_str,
                        thumb_str.as_deref(),
                        Some(&sv.tags),
                        pmx_stats.as_ref(),
                        Some(&counts),
                        Some(sv.savepoints.len() as u64),
                    )?;
                }
            }
        }

        // Register standalone motion/audio project directories cleanly without forcing fake characters!
        for ma in &scan_res.media_assets {
            let work_dir_str = ma.work_dir.to_string_lossy().to_string();
            let kind = if ma.asset_kind.eq_ignore_ascii_case("audio") {
                "audio"
            } else {
                "motion"
            };
            let _ = db.upsert_standalone_asset(kind, &ma.name, &work_dir_str, "workspace_scan", &ma.tags);
        }

        Ok(ScanSummaryResponse {
            characters_found: scan_res.total_characters as u64,
            skins_found: scan_res.total_skins as u64,
            variants_found: scan_res.total_variants as u64,
            new_variants,
            updated_variants,
            save_points_detected: scan_res.total_savepoints as u64,
            files_indexed: scan_res.total_files as u64,
            duration_ms: started.elapsed().as_millis() as u64,
            warnings: scan_res.warnings,
        })
    }

    pub fn get_variant_detail(&self, variant_id: &str) -> Result<VariantDetailResponse, ApiError> {
        let (variant_summary, versions, current_files, work_dir, child_variant_dirs) = {
            let engine = self.lock_engine()?;
            let db = engine.db();
            let variant_summary = db.get_variant_summary(variant_id)?;
            let versions = db.list_versions(variant_id)?;
            let current_ver_id = variant_summary
                .active_version_id
                .clone()
                .or_else(|| versions.first().map(|v| v.id.clone()));
            let current_files: Vec<FileEntryDto> = match current_ver_id {
                Some(ref vid) => db
                    .list_version_files(vid)?
                    .into_iter()
                    .map(FileEntryDto::from)
                    .collect(),
                None => Vec::new(),
            };
            let work_dir = PathBuf::from(&variant_summary.work_dir);
            let child_variant_dirs = collect_other_variant_dir_keys(db, variant_id)?;
            (
                variant_summary,
                versions,
                current_files,
                work_dir,
                child_variant_dirs,
            )
        };

        // Live read-only working files + SavePoints discovery (skipping child variants!)
        let working_files = collect_working_file_dtos(&work_dir, &child_variant_dirs);
        let save_points = if work_dir.is_dir() {
            discover_savepoints_in_dir(&work_dir).unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut summary = variant_summary;
        if !save_points.is_empty() && summary.save_points_count != save_points.len() as u64 {
            summary.save_points_count = save_points.len() as u64;
            summary.has_save_points = true;
        }

        Ok(VariantDetailResponse {
            variant: summary,
            versions,
            current_files,
            working_files,
            save_points,
        })
    }

    pub fn create_version(
        &self,
        variant_id: &str,
        req: CreateVersionHttpRequest,
    ) -> Result<Version, ApiError> {
        let (work_dir, child_variant_dirs) = {
            let engine = self.lock_engine()?;
            let db = engine.db();
            let v = db.get_variant(variant_id)?;
            let child_dirs = collect_other_variant_dir_keys(db, variant_id)?;
            (PathBuf::from(v.work_dir), child_dirs)
        };

        if !work_dir.is_dir() {
            return Err(ApiError::bad_request(format!(
                "Variant working directory does not exist: {}",
                work_dir.display()
            )));
        }

        let files = collect_variant_snapshot_files(&work_dir, &child_variant_dirs)?;
        if files.is_empty() {
            return Err(ApiError::bad_request(format!(
                "No trackable model or texture files found in {}",
                work_dir.display()
            )));
        }

        // Capture fresh PMX quick stats from primary PMX if present
        let pmx_stats = select_primary_pmx_from_inputs(&files)
            .and_then(|p| parse_pmx_summary_file(Path::new(&p.abs_source_path)).ok())
            .map(|summary| map_pmx_stats(&summary.stats));

        // Heavy hashing, Zstd compression & CAS disk writes happen 100% OUTSIDE `self.engine` lock!
        // Hold shared storage IO read guard from staging through commit so concurrent GC/delete cannot race.
        let auto_propagate = req.auto_propagate_dependents.unwrap_or(true);
        let auto_index = req.auto_index_parts.unwrap_or(false);
        let mark_shadow_synced = req.mark_shadow_synced.unwrap_or(false);
        let synced_source_commit_id = req.synced_source_commit_id;
        let generate_glb_preview = req.generate_glb_preview.unwrap_or(false);
        let _io_read = self.acquire_storage_read()?;
        let cas = self.cas_snapshot()?;
        let staged = stage_version_files(&cas, files)?;
        let settings = self.lock_settings()?.clone();

        let (version, has_blend) = {
            let engine = self.lock_engine()?;
            let (version, stored_files) = engine.commit_staged_version(
                CreateVersionInput {
                    variant_id: variant_id.to_string(),
                    parent_version_id: req.parent_version_id,
                    branch_name: req.branch_name,
                    version_label: req.version_label,
                    message: req.message.unwrap_or_default(),
                    is_release: req.is_release.unwrap_or(false),
                    source_type: SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats,
                    files: Vec::new(),
                },
                staged,
            )?;

            if auto_index {
                let _ = index_parts_v2(
                    &engine,
                    &settings,
                    IndexPartsRequest {
                        commit_id: version.id.clone(),
                        file_id: None,
                        include_blend: false,
                    },
                );
            }
            if let Ok((aid, _)) = engine.db().resolve_asset_ids(variant_id) {
                try_mark_shadow_synced_on_commit(
                    &engine,
                    &aid,
                    &version.branch_name,
                    &version.id,
                    mark_shadow_synced,
                    synced_source_commit_id,
                );
                if auto_propagate {
                    let _ = try_auto_propagate_after_commit(
                        &engine,
                        &settings,
                        &aid,
                        &version.branch_name,
                    );
                }
            }
            let has_blend = stored_files.iter().any(|f| f.role == FileRole::Blend);
            (version, has_blend)
        };

        if generate_glb_preview
            && has_blend
            && self.runtime_mode == "desktop"
            && crate::v2_assemblies::blender_available_on_host(&settings)
        {
            if let Err(err) = self.generate_commit_preview_glb_v2(
                &version.id,
                GenerateCommitPreviewGlbRequest::default(),
            ) {
                tracing::warn!(
                    "Non-fatal GLB preview generation failed for version {}: {}",
                    version.id,
                    err.message
                );
            }
        }

        Ok(version)
    }

    pub fn restore_version(
        &self,
        version_id: &str,
        req: RestoreVersionHttpRequest,
    ) -> Result<RestoreReport, ApiError> {
        let default_backup = self.lock_settings()?.auto_safety_backup;
        let engine = self.lock_engine()?;
        let report = engine.restore_version(
            version_id,
            RestoreOptions {
                target_dir: req.target_dir.filter(|s| !s.trim().is_empty()),
                create_safety_backup: req.create_safety_backup.unwrap_or(default_backup),
                backup_message: req.backup_message,
            },
        )?;
        Ok(report)
    }

    pub fn set_version_release(&self, version_id: &str, is_release: bool) -> Result<Version, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.set_version_release(version_id, is_release)?)
    }

    pub fn compare_versions(
        &self,
        req: CompareVersionsRequest,
    ) -> Result<VersionCompareResponse, ApiError> {
        let (from_version, to_version, from_files, to_files, pmx_handles) = {
            let engine = self.lock_engine()?;
            let from_version = engine.db().get_version(&req.from_version_id)?;
            let to_version = engine.db().get_version(&req.to_version_id)?;

            let from_files = engine.db().list_version_files(&from_version.id)?;
            let to_files = engine.db().list_version_files(&to_version.id)?;

            let pmx_handles = select_pmx_diff_pair(&from_files, &to_files).and_then(|(f, t)| {
                let fh = engine.open_archived_file(&f.blake3_hash).ok()?;
                let th = engine.open_archived_file(&t.blake3_hash).ok()?;
                Some((f.rel_path.clone(), fh, t.rel_path.clone(), th))
            });
            (from_version, to_version, from_files, to_files, pmx_handles)
        };

        let from_map: BTreeMap<String, &VersionFile> =
            from_files.iter().map(|f| (f.rel_path.clone(), f)).collect();
        let to_map: BTreeMap<String, &VersionFile> =
            to_files.iter().map(|f| (f.rel_path.clone(), f)).collect();

        let mut file_diffs: Vec<FileDiffEntryDto> = Vec::new();
        let mut added: u64 = 0;
        let mut removed: u64 = 0;
        let mut modified: u64 = 0;
        let mut unchanged: u64 = 0;

        for (rel, to_f) in &to_map {
            match from_map.get(rel) {
                None => {
                    added += 1;
                    file_diffs.push(FileDiffEntryDto {
                        rel_path: rel.clone(),
                        role: to_f.role,
                        status: "added",
                        before_size: None,
                        after_size: Some(to_f.raw_size),
                        before_hash: None,
                        after_hash: Some(to_f.blake3_hash.clone()),
                    });
                }
                Some(from_f) => {
                    if from_f.blake3_hash == to_f.blake3_hash {
                        unchanged += 1;
                        file_diffs.push(FileDiffEntryDto {
                            rel_path: rel.clone(),
                            role: to_f.role,
                            status: "unchanged",
                            before_size: Some(from_f.raw_size),
                            after_size: Some(to_f.raw_size),
                            before_hash: Some(from_f.blake3_hash.clone()),
                            after_hash: Some(to_f.blake3_hash.clone()),
                        });
                    } else {
                        modified += 1;
                        file_diffs.push(FileDiffEntryDto {
                            rel_path: rel.clone(),
                            role: to_f.role,
                            status: "modified",
                            before_size: Some(from_f.raw_size),
                            after_size: Some(to_f.raw_size),
                            before_hash: Some(from_f.blake3_hash.clone()),
                            after_hash: Some(to_f.blake3_hash.clone()),
                        });
                    }
                }
            }
        }

        for (rel, from_f) in &from_map {
            if !to_map.contains_key(rel) {
                removed += 1;
                file_diffs.push(FileDiffEntryDto {
                    rel_path: rel.clone(),
                    role: from_f.role,
                    status: "removed",
                    before_size: Some(from_f.raw_size),
                    after_size: None,
                    before_hash: Some(from_f.blake3_hash.clone()),
                    after_hash: None,
                });
            }
        }

        // Compute real PMX structural diff lock-free from pre-opened CAS handles
        let pmx_diff = pmx_handles.and_then(|(from_rel, from_h, to_rel, to_h)| {
            compute_pmx_diff_from_handles(&from_rel, &from_h, &to_rel, &to_h, &from_files, &to_files)
        });

        Ok(VersionCompareResponse {
            from_version,
            to_version,
            pmx_diff,
            file_diffs,
            summary: FileDiffSummaryDto {
                added,
                removed,
                modified,
                unchanged,
            },
        })
    }

    pub fn get_version_textures(&self, version_id: &str) -> Result<Vec<TextureItemDto>, ApiError> {
        let (texture_items, meta_cache) = {
            let engine = self.lock_engine()?;
            let _ = engine.db().get_version(version_id)?;
            let files = engine.db().list_version_files(version_id)?;
            let filtered: Vec<VersionFile> = files
                .into_iter()
                .filter(|vf| vf.role == FileRole::Texture || vf.role == FileRole::Thumbnail)
                .collect();
            let hashes: Vec<String> = filtered.iter().map(|vf| vf.blake3_hash.clone()).collect();
            let cache = if hashes.is_empty() {
                HashMap::new()
            } else {
                engine
                    .db()
                    .get_blob_image_meta_batch(&hashes)
                    .unwrap_or_default()
            };
            let items: Vec<(VersionFile, Option<ArchivedFileHandle>)> = filtered
                .into_iter()
                .map(|vf| {
                    let handle = if cache.contains_key(&vf.blake3_hash) {
                        None
                    } else {
                        engine.open_archived_file(&vf.blake3_hash).ok()
                    };
                    (vf, handle)
                })
                .collect();
            (items, cache)
        };

        let mut textures = Vec::with_capacity(texture_items.len());
        let mut newly_probed = Vec::new();
        for (vf, handle) in texture_items {
            let fallback_fmt = Path::new(&vf.rel_path)
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_uppercase());

            let (width, height, format) = if let Some(cached) = meta_cache.get(&vf.blake3_hash) {
                (
                    cached.width,
                    cached.height,
                    cached.format.clone().or(fallback_fmt),
                )
            } else {
                // Probe only the first 64 KiB header (lock-free) instead of loading full 4K/8K textures into RAM!
                let meta = handle
                    .and_then(|h| {
                        if h.raw_size == 0 {
                            return None;
                        }
                        let end = (h.raw_size - 1).min(64 * 1024 - 1);
                        h.read_range(0, end)
                            .ok()
                            .and_then(|head| probe_image_bytes(&head, &vf.rel_path))
                    })
                    .or_else(|| {
                        if !vf.abs_source_path.is_empty() && Path::new(&vf.abs_source_path).is_file()
                        {
                            probe_image_file(Path::new(&vf.abs_source_path))
                        } else {
                            None
                        }
                    });
                if let Some(m) = meta {
                    let fmt = m.format.to_string();
                    newly_probed.push(BlobImageMetaRecord {
                        blake3_hash: vf.blake3_hash.clone(),
                        width: Some(m.width),
                        height: Some(m.height),
                        format: Some(fmt.clone()),
                        mime: Some(content_type_for_path(&vf.rel_path).to_string()),
                        updated_at: String::new(),
                    });
                    (Some(m.width), Some(m.height), Some(fmt))
                } else {
                    (None, None, fallback_fmt)
                }
            };

            textures.push(TextureItemDto {
                rel_path: vf.rel_path,
                abs_source_path: if vf.abs_source_path.is_empty() {
                    None
                } else {
                    Some(vf.abs_source_path)
                },
                blake3_hash: Some(vf.blake3_hash),
                raw_size: vf.raw_size,
                width,
                height,
                format,
            });
        }
        self.persist_blob_image_meta(&newly_probed);
        Ok(textures)
    }

    fn persist_blob_image_meta(&self, entries: &[BlobImageMetaRecord]) {
        if entries.is_empty() {
            return;
        }
        if let Ok(engine) = self.lock_engine() {
            let db = engine.db();
            for entry in entries {
                let _ = db.upsert_blob_image_meta(
                    &entry.blake3_hash,
                    entry.width,
                    entry.height,
                    entry.format.as_deref(),
                    entry.mime.as_deref(),
                );
            }
        }
    }

    pub fn import_savepoints(&self, variant_id: &str) -> Result<ImportSavePointsResponse, ApiError> {
        let work_dir = {
            let engine = self.lock_engine()?;
            let v = engine.db().get_variant(variant_id)?;
            PathBuf::from(v.work_dir)
        };

        let mut entries = discover_savepoints_in_dir(&work_dir)?;
        // SavePoints manifest is newest-first; import oldest-first to preserve parent chain.
        entries.reverse();

        let cas = self.cas_snapshot()?;
        let mut imported = Vec::new();
        let mut skipped_count: u64 = 0;

        for sp in &entries {
            if !sp.snapshot_path.is_file() {
                skipped_count += 1;
                continue;
            }
            let already_imported = {
                let engine = self.lock_engine()?;
                engine
                    .db()
                    .find_version_by_source_ref(variant_id, SourceType::Savepoints, &sp.id)?
                    .is_some()
            };
            if already_imported {
                skipped_count += 1;
                continue;
            }

            let blend_rel = sp
                .blend_path
                .strip_prefix(&work_dir)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .or_else(|| {
                    sp.blend_path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                })
                .unwrap_or_else(|| format!("{}.blend", sp.version_label));

            let mut files = vec![SnapshotFileInput {
                rel_path: normalize_rel_path(&blend_rel)?,
                abs_source_path: sp.snapshot_path.to_string_lossy().to_string(),
                role: FileRole::Blend,
            }];

            if let Some(ref thumb) = sp.thumbnail_path {
                if thumb.is_file() {
                    files.push(SnapshotFileInput {
                        rel_path: format!("_savepoints/{}_thumbnail.png", sp.version_label),
                        abs_source_path: thumb.to_string_lossy().to_string(),
                        role: FileRole::Thumbnail,
                    });
                }
            }

            let is_release = matches!(
                sp.tag.to_ascii_uppercase().as_str(),
                "STABLE" | "MILESTONE"
            );
            let msg = if sp.message.trim().is_empty() {
                format!("SavePoints {} ({})", sp.version_label, sp.timestamp)
            } else {
                sp.message.clone()
            };

            // Stage SavePoint files into CAS lock-free before committing metadata!
            let staged = stage_version_files(&cas, files)?;
            let engine = self.lock_engine()?;
            let (ver, _) = engine.commit_staged_version(
                CreateVersionInput {
                    variant_id: variant_id.to_string(),
                    parent_version_id: None,
                    branch_name: Some("savepoints".to_string()),
                    version_label: Some(sp.version_label.clone()),
                    message: msg,
                    is_release,
                    source_type: SourceType::Savepoints,
                    source_ref: Some(sp.id.clone()),
                    thumbnail_path: sp
                        .thumbnail_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().to_string()),
                    pmx_stats: None,
                    files: Vec::new(),
                },
                staged,
            )?;
            imported.push(ver);
        }

        Ok(ImportSavePointsResponse {
            imported_count: imported.len() as u64,
            skipped_count,
            versions: imported,
        })
    }

    pub fn launch_external_app(
        &self,
        req: LaunchExternalRequest,
    ) -> Result<LaunchExternalResponse, ApiError> {
        if !cfg!(windows) {
            return Err(ApiError::bad_request(
                "当前运行在 NAS / Linux 服务器模式下，无法直接拉起本地桌面软件，请复制路径或在 Windows 客户端打开。",
            ));
        }
        let settings = self.lock_settings()?.clone();
        let app = parse_external_app(&req.app)?;

        let exe_path: Option<PathBuf> = match app {
            ExternalApp::Blender => non_empty_path(&settings.blender_path),
            ExternalApp::PmxEditor => non_empty_path(&settings.pmx_editor_path),
            ExternalApp::MarvelousDesigner => non_empty_path(&settings.md_path),
            ExternalApp::Explorer => None,
        };

        let target = Path::new(&req.target_path);
        let res = launch_external(app, exe_path.as_deref(), target)?;
        Ok(LaunchExternalResponse {
            launched: res.launched,
            message: Some(res.command_summary),
        })
    }

    pub fn export_release_package(
        &self,
        version_id: &str,
        req: ExportReleaseHttpRequest,
    ) -> Result<ExportReleaseResponse, ApiError> {
        let (version, variant, version_files, handles, vault_root) = {
            let engine = self.lock_engine()?;
            let version = engine.db().get_version(version_id)?;
            let variant = engine.db().get_variant(&version.variant_id)?;
            let version_files = engine.db().list_version_files(version_id)?;
            let mut handles: HashMap<String, ArchivedFileHandle> =
                HashMap::with_capacity(version_files.len());
            for vf in &version_files {
                if !handles.contains_key(&vf.blake3_hash) {
                    let h = engine.open_archived_file(&vf.blake3_hash)?;
                    handles.insert(vf.blake3_hash.clone(), h);
                }
            }
            (
                version,
                variant,
                version_files,
                handles,
                engine.vault_root().to_path_buf(),
            )
        };

        // Stage exact historical version bytes from CAS lock-free into a temporary directory
        let staging = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
        let mut pkg_files: Vec<PackageFileEntry> = Vec::with_capacity(version_files.len());
        let mut has_pmx = false;

        for vf in &version_files {
            let safe_rel = normalize_rel_path(&vf.rel_path)?;
            let staged_path = staging.path().join(Path::new(&safe_rel));
            if let Some(parent) = staged_path.parent() {
                fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
            }
            let handle = handles.get(&vf.blake3_hash).ok_or_else(|| {
                ApiError::missing_dependency(vec![format!("{} ({})", vf.rel_path, vf.blake3_hash)])
            })?;
            {
                let mut writer = std::io::BufWriter::new(
                    fs::File::create(&staged_path)
                        .map_err(|e| ApiError::internal(e.to_string()))?,
                );
                handle.stream_to_writer(&mut writer)?;
                std::io::Write::flush(&mut writer)
                    .map_err(|e| ApiError::internal(e.to_string()))?;
            }

            if vf.role == FileRole::Pmx {
                has_pmx = true;
            }
            pkg_files.push(PackageFileEntry {
                rel_path: safe_rel,
                source_path: staged_path,
                role: Some(vf.role.as_str().to_string()),
            });
        }

        let output_dir = req
            .output_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| vault_root.join("exports"));

        let pack_req = ReleasePackageRequest {
            model_name: variant.name.clone(),
            version_label: version.version_label.clone(),
            changelog: version.message.clone(),
            output_dir,
            package_name: None,
            pmx_source_path: None,
            blend_source_path: None,
            files: pkg_files,
            include_blend: req.include_blend.unwrap_or(false),
            include_readme: req.include_readme.unwrap_or(true),
            create_zip: req.as_zip.unwrap_or(false),
            only_referenced_textures: has_pmx,
        };

        let result = run_packager(&pack_req)?;
        Ok(ExportReleaseResponse {
            output_path: result.output_path.to_string_lossy().to_string(),
            file_count: result.included_files.len() as u64,
            total_bytes: result.total_bytes,
            is_zip: result.zip_path.is_some(),
        })
    }

    pub fn get_settings(&self) -> Result<AppSettings, ApiError> {
        Ok(self.lock_settings()?.clone())
    }

    pub fn get_remote_session_cookie(&self, target_url: &str) -> Option<String> {
        let key = crate::v2_mirror::normalize_origin_key(target_url)?;
        let guard = self.remote_sessions.read().unwrap_or_else(|e| e.into_inner());
        guard
            .get(&key)
            .map(|s| s.trim())
            .filter(|s| crate::defaults::is_valid_session_cookie_value(s))
            .map(ToOwned::to_owned)
    }

    pub fn set_remote_session_cookie(&self, target_url: &str, cookie_val: &str) {
        let Some(key) = crate::v2_mirror::normalize_origin_key(target_url) else {
            return;
        };
        let val = cookie_val.trim();
        if !crate::defaults::is_valid_session_cookie_value(val) {
            return;
        }
        let snapshot = {
            let mut guard = self.remote_sessions.write().unwrap_or_else(|e| e.into_inner());
            guard.insert(key, val.to_string());
            if self.runtime_mode == "desktop" {
                Some(guard.clone())
            } else {
                None
            }
        };
        if let Some(map) = snapshot {
            crate::defaults::save_remote_sessions(&map);
        }
    }

    pub fn clear_remote_session_cookie(&self, target_url: &str) {
        let Some(key) = crate::v2_mirror::normalize_origin_key(target_url) else {
            return;
        };
        let snapshot = {
            let mut guard = self.remote_sessions.write().unwrap_or_else(|e| e.into_inner());
            let removed = guard.remove(&key).is_some();
            if removed && self.runtime_mode == "desktop" {
                Some(guard.clone())
            } else {
                None
            }
        };
        if let Some(map) = snapshot {
            crate::defaults::save_remote_sessions(&map);
        }
    }

    pub fn update_settings(&self, mut new_settings: AppSettings) -> Result<AppSettings, ApiError> {
        new_settings
            .extra
            .retain(|k, _| !vault_core::VaultDb::is_protected_internal_setting_key(k));
        let mut current = self.lock_settings()?;
        let vault_changed = !new_settings.vault_root.trim().is_empty()
            && new_settings.vault_root != current.vault_root;

        {
            let mut engine = self.lock_engine()?;
            if vault_changed {
                let old_mirror_cfg = engine
                    .db()
                    .get_setting(vault_core::VaultDb::EDGE_MIRROR_CONFIG_SETTING_KEY)
                    .ok()
                    .flatten();
                let old_mirror_prefs = engine
                    .db()
                    .get_setting(vault_core::VaultDb::EDGE_MIRROR_PREFS_SETTING_KEY)
                    .ok()
                    .flatten();
                let new_engine = VaultEngine::open(&new_settings.vault_root)?;
                new_engine.db().save_app_settings(&new_settings)?;
                if new_engine
                    .db()
                    .get_setting(vault_core::VaultDb::EDGE_MIRROR_CONFIG_SETTING_KEY)
                    .ok()
                    .flatten()
                    .is_none()
                {
                    if let Some(ref cfg_val) = old_mirror_cfg {
                        let _ = new_engine
                            .db()
                            .set_setting(vault_core::VaultDb::EDGE_MIRROR_CONFIG_SETTING_KEY, cfg_val);
                    }
                    if let Some(ref prefs_val) = old_mirror_prefs {
                        let _ = new_engine
                            .db()
                            .set_setting(vault_core::VaultDb::EDGE_MIRROR_PREFS_SETTING_KEY, prefs_val);
                    }
                }
                let new_cas = new_engine.cas().clone();
                *engine = new_engine;
                if let Ok(mut cas_guard) = self.cas.write() {
                    *cas_guard = new_cas;
                }
                self.invalidate_auth_cache();
            } else {
                engine.db().save_app_settings(&new_settings)?;
            }
        }

        *current = new_settings.clone();
        drop(current);
        if self.runtime_mode == "desktop" {
            crate::defaults::save_bootstrap_paths(
                &new_settings.vault_root,
                &new_settings.workspace_root,
            );
        }
        Ok(new_settings)
    }

    pub fn verify_vault(&self) -> Result<VaultVerifyResponse, ApiError> {
        // Phase 1: Pure SQLite metadata snapshot (sub-millisecond, 0 disk I/O)
        let targets = {
            let engine = self.lock_engine()?;
            engine.snapshot_verify_targets()?
        };

        // Phase 2: Stream & BLAKE3-verify every object/chunk on disk 100% LOCK-FREE!
        let cas = self.cas_snapshot()?;
        let report = execute_verify_targets(&cas, targets);

        // Phase 3: Recompute ref counts & stats under brief SQLite lock
        let (unreferenced, stats) = {
            let engine = self.lock_engine()?;
            let unreferenced = engine.db().recompute_blob_ref_counts()?.len() as u64;
            let stats = engine.get_vault_stats()?;
            (unreferenced, stats)
        };

        Ok(VaultVerifyResponse {
            ok: report.ok,
            checked_blobs: report.checked_blobs,
            valid_blobs: report.valid_blobs,
            corrupted_blobs: report
                .corrupted_blobs
                .into_iter()
                .map(|c| format!("{}: {}", c.blake3_hash, c.reason))
                .collect(),
            missing_blobs: report.missing_blobs,
            unreferenced_blobs: unreferenced,
            total_bytes_verified: report.total_bytes_verified,
            stats,
        })
    }

    pub fn generate_thumbnails(
        &self,
        req: GenerateThumbnailsRequest,
    ) -> Result<GenerateThumbnailsResponse, ApiError> {
        self.require_preview_client()?;
        let settings = self.lock_settings()?.clone();
        let (targets, thumbs_dir) = {
            let engine = self.lock_engine()?;
            let thumbs_dir = engine.cas().thumbnails_dir();
            let list = match req.variant_id.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(vid) => vec![engine.db().get_variant(vid)?],
                None => engine.db().list_variants()?,
            };
            (list, thumbs_dir)
        };

        let force = req.force.unwrap_or(false);
        let default_mode = if req.variant_id.is_some() { "auto" } else { "fast" };
        let mode = req
            .mode
            .as_deref()
            .filter(|m| matches!(*m, "auto" | "fast" | "blender"))
            .unwrap_or(default_mode);

        let mut generated: u64 = 0;
        let mut skipped: u64 = 0;
        let mut failed: u64 = 0;
        let mut updated_variants: Vec<String> = Vec::new();

        for var in targets {
            if !force {
                if let Some(ref existing) = var.thumbnail_path {
                    if Path::new(existing).is_file() {
                        skipped += 1;
                        continue;
                    }
                }
            }

            let out_png = thumbs_dir.join(format!("{}.png", var.id));
            let work_dir = Path::new(&var.work_dir);
            if !work_dir.is_dir() {
                skipped += 1;
                continue;
            }

            match run_python_thumbnail(
                &settings.python_path,
                work_dir,
                &out_png,
                Some(&settings.blender_path),
                mode,
            ) {
                Ok(res) if res.ok => {
                    if let Some(out_path) = res.output_path {
                        if Path::new(&out_path).is_file() {
                            let engine = self.lock_engine()?;
                            engine.db().update_variant_thumbnail(&var.id, &out_path)?;
                            generated += 1;
                            updated_variants.push(var.id);
                        } else {
                            skipped += 1;
                        }
                    } else {
                        skipped += 1;
                    }
                }
                Ok(_) | Err(_) => {
                    failed += 1;
                }
            }
        }

        Ok(GenerateThumbnailsResponse {
            generated,
            skipped,
            failed,
            updated_variants,
        })
    }

    pub fn resolve_raw_file_path(
        &self,
        candidate_path: &str,
    ) -> Result<(PathBuf, u64, &'static str), ApiError> {
        let cache_dir = self.cas_snapshot()?.cache_dir();
        let allowed_roots = {
            let settings = self.lock_settings()?;
            let mut roots = vec![
                PathBuf::from(&settings.workspace_root),
                PathBuf::from(&settings.vault_root),
                cache_dir,
            ];
            if !self.defaults.workspace_root.is_empty() {
                roots.push(PathBuf::from(&self.defaults.workspace_root));
            }
            roots
        };

        let validated = validate_allowed_file_path(candidate_path, &allowed_roots)
            .map_err(ApiError::forbidden)?;
        let len = fs::metadata(&validated)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .len();
        let mime = content_type_for_path(candidate_path);
        Ok((validated, len, mime))
    }

    pub fn open_blob_handle(&self, hash: &str) -> Result<ArchivedFileHandle, ApiError> {
        let engine = self.lock_engine()?;
        match engine.open_archived_file(hash) {
            Ok(handle) => {
                let _ = engine.db().touch_blob_lru(hash, None);
                Ok(handle)
            }
            Err(VaultError::BlobMissing { hash: missing, .. }) => {
                if let Ok(Some((ver, _pcf))) = engine.db().find_pending_commit_for_blob(&missing) {
                    if let Err(conflict_err) = ensure_commit_materialized(&ver) {
                        return Err(conflict_err);
                    }
                }
                Err(ApiError::not_found(format!("Blob not found: {missing}")))
            }
            Err(other) => Err(ApiError::from(other)),
        }
    }

    pub fn read_raw_file(&self, candidate_path: &str) -> Result<(Vec<u8>, &'static str), ApiError> {
        let (validated, _len, mime) = self.resolve_raw_file_path(candidate_path)?;
        let bytes = fs::read(&validated).map_err(|e| ApiError::internal(e.to_string()))?;
        Ok((bytes, mime))
    }

    pub fn read_blob_raw(&self, hash: &str) -> Result<(Vec<u8>, &'static str), ApiError> {
        let handle = self.open_blob_handle(hash)?;
        let bytes = handle.read_all()?;
        let mime = sniff_content_type(&bytes);
        Ok((bytes, mime))
    }

    pub fn read_blob_bytes(&self, hash: &str) -> Result<Vec<u8>, ApiError> {
        let handle = {
            let engine = self.lock_engine()?;
            engine.open_archived_file(hash)?
        };
        Ok(handle.read_all()?)
    }

    // -------------------------------------------------------------------------
    // NAS Sync Server Primitives
    // -------------------------------------------------------------------------

    pub fn check_blobs(&self, req: BlobCheckRequest) -> Result<BlobCheckResponse, ApiError> {
        let _io_read = self.acquire_storage_read()?;
        let cas = self.cas_snapshot()?;
        let mut existing_on_disk = Vec::new();
        let mut missing = Vec::new();
        let mut seen = HashSet::new();

        // Phase 1: Disk existence probes run 100% OUTSIDE `self.engine` lock!
        for raw_hash in &req.hashes {
            let h = raw_hash.trim().to_ascii_lowercase();
            if h.is_empty() || !seen.insert(h.clone()) {
                continue;
            }
            if let Some((_path, comp, stored_size)) = cas.locate_existing_blob(&h)? {
                existing_on_disk.push((h, comp, stored_size));
            } else {
                missing.push(h);
            }
        }

        // Phase 2: Fast SQLite check to find any on-disk orphan blobs missing DB rows
        let missing_in_db: Vec<(String, vault_core::CompressionKind, u64)> =
            if existing_on_disk.is_empty() {
                Vec::new()
            } else {
                let engine = self.lock_engine()?;
                let mut orphans = Vec::new();
                for (h, comp, stored_size) in &existing_on_disk {
                    if engine.db().get_blob(h)?.is_none() {
                        orphans.push((h.clone(), *comp, *stored_size));
                    }
                }
                orphans
            };

        // Phase 3: Only decompress orphans OUTSIDE lock, then register in a tiny SQLite lock.
        // If an orphan `.zst` fails verification, report it as missing so the client re-uploads cleanly.
        let mut corrupt_orphans = HashSet::new();
        let mut corrupt_to_delete: Vec<(String, vault_core::CompressionKind)> = Vec::new();
        if !missing_in_db.is_empty() {
            let mut recovered = Vec::with_capacity(missing_in_db.len());
            for (h, comp, stored_size) in missing_in_db {
                // Stream-verify zstd orphans via vault-core's 64 KiB buffered decoder instead of
                // loading entire blobs into RAM; uncompressed blobs already equal `stored_size`.
                let raw_size = match comp {
                    vault_core::CompressionKind::None => stored_size,
                    vault_core::CompressionKind::Zstd => match cas.verify_blob(&h, comp) {
                        Ok(sz) => sz,
                        Err(err) => {
                            tracing::warn!(
                                "check_blobs: orphan zstd blob '{h}' failed verification; marking missing for re-upload: {err}"
                            );
                            if is_corruption_verify_error(&err) {
                                corrupt_to_delete.push((h.clone(), comp));
                            }
                            corrupt_orphans.insert(h);
                            continue;
                        }
                    },
                };
                recovered.push((h, raw_size, stored_size, comp));
            }
            if !recovered.is_empty() {
                let engine = self.lock_engine()?;
                for (h, raw_size, stored_size, comp) in recovered {
                    let _ = engine
                        .db()
                        .ensure_blob_present(&h, raw_size, stored_size, comp);
                }
            }
        }

        let mut existing = Vec::with_capacity(existing_on_disk.len());
        let mut pending_missing = Vec::new();
        for (h, _, _) in existing_on_disk {
            if corrupt_orphans.contains(&h) {
                pending_missing.push(h);
            } else {
                existing.push(h);
            }
        }
        // Pin existing blobs briefly BEFORE releasing `_io_read` so a concurrent delete/GC cannot
        // remove any verified blob during the lock upgrade window below.
        self.pin_cas_hashes(&existing);

        // Remove corrupt untracked orphans under exclusive `storage_io_gate` write lock so a
        // concurrent upload cannot short-circuit onto a corrupt `.zst` via `locate_existing_blob`
        // and permanently register it in SQLite (and so in-flight uploads are never deleted).
        if !corrupt_to_delete.is_empty() {
            drop(_io_read);
            let _io_write = self.acquire_storage_write()?;
            let cas = self.cas_snapshot()?;
            let pinned = self.active_pinned_hashes();
            let confirmed_orphans: Vec<(String, vault_core::CompressionKind)> = {
                let engine = self.lock_engine()?;
                let mut confirmed = Vec::new();
                for (h, comp) in corrupt_to_delete {
                    if pinned.contains(&h) {
                        tracing::warn!(
                            "check_blobs: skipped deleting corrupt orphan blob '{h}' ({comp:?}) because it is actively pinned"
                        );
                        continue;
                    }
                    if engine.db().get_blob(&h)?.is_none() {
                        confirmed.push((h, comp));
                    }
                }
                confirmed
            };
            for (h, comp) in confirmed_orphans {
                match cas.verify_blob(&h, comp) {
                    Err(ref err) if is_corruption_verify_error(err) => {
                        match cas.delete_blob_file(&h, comp) {
                            Ok(true) => {
                                tracing::warn!(
                                    "check_blobs: removed corrupt untracked orphan blob '{h}' ({comp:?}) before marking missing"
                                );
                            }
                            Ok(false) => {}
                            Err(del_err) => {
                                tracing::warn!(
                                    "check_blobs: failed to remove corrupt untracked orphan blob '{h}' ({comp:?}): {del_err}"
                                );
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(
                            "check_blobs: skipped deleting orphan blob '{h}' ({comp:?}) due to non-corruption error: {err}"
                        );
                    }
                    Ok(_) => {}
                }
            }
        }

        missing.extend(pending_missing);
        Ok(BlobCheckResponse { existing, missing })
    }

    pub fn put_verified_blob(
        &self,
        expected_hash: &str,
        data: &[u8],
    ) -> Result<PutBlobResponse, ApiError> {
        self.put_verified_blob_with_codec(expected_hash, data, None, None)
    }

    pub fn put_verified_blob_with_codec(
        &self,
        expected_hash: &str,
        data: &[u8],
        codec: Option<&str>,
        expected_raw_size: Option<u64>,
    ) -> Result<PutBlobResponse, ApiError> {
        // Phase 1: BLAKE3 verify (+ optional Zstd compress OR streaming Zstd verify) + atomic disk write 100% LOCK-FREE!
        let _io_read = self.acquire_storage_read()?;
        self.pin_cas_hashes([expected_hash]);
        let cas = self.cas_snapshot()?;
        let info = match codec.map(|c| c.trim().to_ascii_lowercase()).as_deref() {
            Some("zstd") => {
                cas.put_blob_precompressed_zstd_verified(expected_hash, data, expected_raw_size)?
            }
            Some("") | Some("none") | Some("raw") | None => {
                if let Some(exp) = expected_raw_size {
                    if data.len() as u64 != exp {
                        return Err(ApiError::bad_request(format!(
                            "Raw size mismatch: expected {exp}, got {}",
                            data.len()
                        )));
                    }
                }
                cas.put_bytes_verified(expected_hash, data)?
            }
            Some(other) => {
                return Err(ApiError::bad_request(format!(
                    "Unsupported X-Vault-Codec '{other}' (expected 'zstd' or 'none')"
                )));
            }
        };

        // Phase 2: Sub-millisecond SQLite metadata upsert ONLY
        let db_existed = {
            let engine = self.lock_engine()?;
            engine.db().ensure_blob_present(
                &info.blake3_hash,
                info.raw_size,
                info.stored_size,
                info.compression,
            )?
        };
        let existed = info.deduplicated && db_existed;
        self.pin_cas_hashes([info.blake3_hash.as_str()]);
        Ok(PutBlobResponse {
            blake3_hash: info.blake3_hash,
            raw_size: info.raw_size,
            stored_size: info.stored_size,
            existed,
        })
    }

    /// Streaming temp-file variant of `put_verified_blob_with_codec` that NEVER buffers the full
    /// HTTP upload body in RAM. Keeps the in-flight upload pin and runs BLAKE3 + Zstd 100% lock-free.
    pub fn put_verified_blob_file_with_codec(
        &self,
        expected_hash: &str,
        source_path: &Path,
        precompressed_zstd: bool,
        expected_raw_size: Option<u64>,
    ) -> Result<PutBlobResponse, ApiError> {
        self.put_verified_blob_file_with_codec_capped(
            expected_hash,
            source_path,
            precompressed_zstd,
            expected_raw_size,
            None,
        )
    }

    /// Same as `put_verified_blob_file_with_codec`, plus an optional streaming decompression cap
    /// (`max_raw_bytes`) enforced mid-loop inside `vault-core` for `.zst` inputs.
    pub fn put_verified_blob_file_with_codec_capped(
        &self,
        expected_hash: &str,
        source_path: &Path,
        precompressed_zstd: bool,
        expected_raw_size: Option<u64>,
        max_raw_bytes: Option<u64>,
    ) -> Result<PutBlobResponse, ApiError> {
        let _io_read = self.acquire_storage_read()?;
        self.pin_cas_hashes([expected_hash]);
        let cas = self.cas_snapshot()?;
        let info = cas.put_blob_file_verified_capped(
            expected_hash,
            source_path,
            precompressed_zstd,
            expected_raw_size,
            max_raw_bytes,
        )?;
        let db_existed = {
            let engine = self.lock_engine()?;
            engine.db().ensure_blob_present(
                &info.blake3_hash,
                info.raw_size,
                info.stored_size,
                info.compression,
            )?
        };
        let existed = info.deduplicated && db_existed;
        self.pin_cas_hashes([info.blake3_hash.as_str()]);
        Ok(PutBlobResponse {
            blake3_hash: info.blake3_hash,
            raw_size: info.raw_size,
            stored_size: info.stored_size,
            existed,
        })
    }

    /// Lock-free read of the raw on-disk CAS blob bytes (`.zst` or `.raw`) for pre-compressed push.
    pub fn read_raw_blob_on_disk(
        &self,
        hash: &str,
    ) -> Result<Option<(Vec<u8>, vault_core::CompressionKind)>, ApiError> {
        let cas = self.cas_snapshot()?;
        Ok(cas.read_raw_blob_on_disk(hash)?)
    }

    /// Lock-free read of the raw on-disk CAS chunk bytes (`.zst` or `.raw`) for pre-compressed push.
    pub fn read_raw_chunk_on_disk(
        &self,
        hash: &str,
    ) -> Result<Option<(Vec<u8>, vault_core::CompressionKind)>, ApiError> {
        let cas = self.cas_snapshot()?;
        Ok(cas.read_raw_chunk_on_disk(hash)?)
    }

    pub fn receive_synced_version(
        &self,
        mut payload: SyncReceiveVersionPayload,
    ) -> Result<SyncReceiveVersionResult, ApiError> {
        if payload.version_id.trim().is_empty() {
            return Err(ApiError::bad_request("versionId cannot be empty"));
        }

        // Fast idempotency check before probing disk
        {
            let engine = self.lock_engine()?;
            if let Ok(existing_ver) = engine.db().get_version(&payload.version_id) {
                return Ok(SyncReceiveVersionResult {
                    version_id: existing_ver.id,
                    variant_id: existing_ver.variant_id,
                    synced: true,
                    already_existed: true,
                });
            }
        }

        // Locate all referenced blobs on disk OUTSIDE `self.engine` lock!
        let _io_read = self.acquire_storage_read()?;
        let cas = self.cas_snapshot()?;
        let files = std::mem::take(&mut payload.files);
        let committed_hashes: Vec<String> = files.iter().map(|f| f.blake3_hash.clone()).collect();
        let resolved = VaultEngine::locate_synced_version_blobs(&cas, files)?;

        let engine = self.lock_engine()?;
        let res = engine.receive_synced_version_with_resolved(payload, resolved)?;
        self.unpin_cas_hashes(&committed_hashes);
        Ok(res)
    }

    pub fn get_version_bundle(&self, version_id: &str) -> Result<VersionBundleResponse, ApiError> {
        let engine = self.lock_engine()?;
        let db = engine.db();
        let version = db.get_version(version_id)?;
        let (character, skin, variant) = db.get_character_and_skin_for_variant(&version.variant_id)?;
        let files = db.list_version_files(&version.id)?;
        let asset_kind = db.get_asset_record(&version.variant_id).ok().map(|a| a.kind);
        Ok(VersionBundleResponse {
            character,
            skin,
            variant,
            version,
            files,
            asset_kind,
        })
    }

    // -------------------------------------------------------------------------
    // Variant Organization & Thumbnail Upload
    // -------------------------------------------------------------------------

    pub fn update_variant(
        &self,
        variant_id: &str,
        req: UpdateVariantHttpRequest,
    ) -> Result<VariantSummary, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.db().update_variant_metadata(
            variant_id,
            UpdateVariantInput {
                name: req.name,
                character_name: req.character_name,
                skin_name: req.skin_name,
                work_dir: req.work_dir,
                tags: req.tags,
            },
        )?)
    }

    pub fn upload_variant_thumbnail(
        &self,
        variant_id: &str,
        bytes: &[u8],
        content_type: Option<&str>,
        slot: u8,
    ) -> Result<UploadThumbnailResponse, ApiError> {
        if slot > 1 {
            return Err(ApiError::bad_request(
                "Invalid thumbnail slot: expected 0 (primary) or 1 (secondary)",
            ));
        }
        if bytes.is_empty() {
            return Err(ApiError::bad_request("Thumbnail image payload cannot be empty"));
        }
        let ext = detect_thumbnail_extension(bytes, content_type).ok_or_else(|| {
            ApiError::bad_request(
                "Unsupported thumbnail format; expected PNG, JPEG, or WebP image bytes",
            )
        })?;

        let safe_stem: String = variant_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        if safe_stem.is_empty() {
            return Err(ApiError::bad_request("Invalid variant ID"));
        }
        let file_stem = if slot == 1 {
            format!("{safe_stem}_2")
        } else {
            safe_stem
        };

        // Verify variant exists under brief lock before touching disk
        {
            let engine = self.lock_engine()?;
            let _ = engine.db().get_variant(variant_id)?;
        }

        // Disk writes & atomic rename happen 100% OUTSIDE `self.engine` lock!
        let thumbs_dir = self.cas_snapshot()?.thumbnails_dir();
        fs::create_dir_all(&thumbs_dir).map_err(|e| ApiError::internal(e.to_string()))?;

        // Clean up any older thumbnail with a different image extension for this slot
        for old_ext in ["png", "jpg", "webp"] {
            if old_ext != ext {
                let old_path = thumbs_dir.join(format!("{file_stem}.{old_ext}"));
                let _ = fs::remove_file(old_path);
            }
        }

        let target_path = thumbs_dir.join(format!("{file_stem}.{ext}"));
        let tmp_path = thumbs_dir.join(format!(".tmp-{file_stem}-{}.{ext}", uuid::Uuid::new_v4()));
        fs::write(&tmp_path, bytes).map_err(|e| ApiError::internal(e.to_string()))?;
        if target_path.exists() {
            let _ = fs::remove_file(&target_path);
        }
        fs::rename(&tmp_path, &target_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            ApiError::internal(e.to_string())
        })?;

        let path_str = target_path.to_string_lossy().to_string();
        let preview_images = {
            let engine = self.lock_engine()?;
            if slot == 1 {
                engine
                    .db()
                    .update_variant_secondary_thumbnail(variant_id, Some(&path_str))?;
            } else {
                engine.db().update_variant_thumbnail(variant_id, &path_str)?;
            }
            engine.db().get_variant_summary(variant_id)?.preview_images
        };

        Ok(UploadThumbnailResponse {
            variant_id: variant_id.to_string(),
            slot,
            thumbnail_path: path_str,
            preview_images,
            size_bytes: bytes.len() as u64,
        })
    }

    pub fn delete_variant_thumbnail(
        &self,
        variant_id: &str,
        slot: u8,
    ) -> Result<DeleteThumbnailResponse, ApiError> {
        if slot > 1 {
            return Err(ApiError::bad_request(
                "Invalid thumbnail slot: expected 0 (primary) or 1 (secondary)",
            ));
        }

        let safe_stem: String = variant_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let file_stem = if slot == 1 {
            format!("{safe_stem}_2")
        } else {
            safe_stem
        };

        // Verify variant exists and clear DB field under short lock
        let preview_images = {
            let engine = self.lock_engine()?;
            let _ = engine.db().get_variant(variant_id)?;
            if slot == 1 {
                engine
                    .db()
                    .update_variant_secondary_thumbnail(variant_id, None)?;
            } else {
                engine.db().clear_variant_primary_thumbnail(variant_id)?;
            }
            engine.db().get_variant_summary(variant_id)?.preview_images
        };

        // Remove cached slot image files from disk lock-free
        let thumbs_dir = self.cas_snapshot()?.thumbnails_dir();
        for ext in ["png", "jpg", "webp"] {
            let p = thumbs_dir.join(format!("{file_stem}.{ext}"));
            if p.is_file() {
                let _ = fs::remove_file(p);
            }
        }

        Ok(DeleteThumbnailResponse {
            deleted: true,
            variant_id: variant_id.to_string(),
            slot,
            preview_images,
        })
    }

    pub(crate) fn remove_cached_variant_thumbnails(&self, variant_id: &str) {
        let Ok(cas) = self.cas_snapshot() else {
            return;
        };
        let thumbs_dir = cas.thumbnails_dir();
        let safe_stem: String = variant_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        for stem in [safe_stem.clone(), format!("{safe_stem}_2")] {
            for ext in ["png", "jpg", "webp"] {
                let p = thumbs_dir.join(format!("{stem}.{ext}"));
                if p.is_file() {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }

    pub fn delete_variant(
        &self,
        variant_id: &str,
        force: bool,
    ) -> Result<DeleteVariantResponse, ApiError> {
        let _io_write = self.acquire_storage_write()?;
        let pinned = self.active_pinned_hashes();
        let reclaim = {
            let engine = self.lock_engine()?;
            let mut unpin_ids = vec![variant_id.to_string()];
            if let Ok((aid, _)) = engine.db().resolve_asset_ids(variant_id) {
                if !aid.is_empty() && aid != variant_id {
                    unpin_ids.push(aid);
                }
            }
            let released = engine.db().list_variant_file_hashes(variant_id)?;
            engine.db().delete_variant(variant_id, force)?;
            let reclaim = engine.sweep_unreferenced_storage_with_options(
                &pinned,
                Some(&released),
                vault_core::ORPHAN_DISK_GRACE,
            )?;
            unpin_mirror_asset_ids(&engine, &unpin_ids);
            reclaim
        };
        self.remove_cached_variant_thumbnails(variant_id);
        Ok(DeleteVariantResponse {
            deleted: true,
            variant_id: variant_id.to_string(),
            reclaimed_bytes: reclaim.reclaimed_bytes,
            removed_blobs: reclaim.removed_blobs,
            removed_chunks: reclaim.removed_chunks,
        })
    }

    pub fn prune_empty_variants(&self) -> Result<PruneEmptyReport, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.db().prune_empty_variants()?)
    }

    // -------------------------------------------------------------------------
    // M1 / M2 /api/v2 Operations (Assets, Refs, DAG, Merge, Downloads, Restores)
    // -------------------------------------------------------------------------

    pub fn capabilities_v2(&self) -> Result<CapabilitiesV2Response, ApiError> {
        let mmd_cap = probe_mmd_analyzer_capabilities();
        let settings = self.lock_settings()?;
        let has_blender = {
            let p = settings.blender_path.trim();
            !p.is_empty() && (Path::new(p).is_file() || cfg!(windows))
        };
        Ok(CapabilitiesV2Response {
            api_version: 2,
            storage_layouts: vec!["whole_blob".to_string(), "chunked".to_string()],
            supports_branch_graph: true,
            supports_merge: true,
            supports_range_download: true,
            supports_zip64: true,
            workspace_write: is_workspace_write_enabled(&self.runtime_mode),
            chunked_read: true,
            chunked_write: true,
            mmd_analysis: mmd_cap.engine,
            supports_parts_index: true,
            supports_media_studio: true,
            supports_3d_preview: true,
            client_preview_only: self.runtime_mode != "desktop",
            supports_outfit_assembly: true,
            supports_blend_assembly: has_blender,
            supports_references: true,
            supports_history_prune: true,
            supports_commit_verify: true,
            supports_branch_compose: true,
            supports_export_shadow: true,
            supports_glb_preview_sidecar: true,
            supports_custom_part_slots: true,
            supports_assembly_recipes: true,
            supports_exact_pmx_restore: true,
            supports_composition_sync: true,
            supports_skill_hub: true,
            supports_remote_mcp: true,
            supports_placeholder_commits: true,
            supports_edge_mirror: true,
            supports_client_releases: true,
            supports_net_speedtest: true,
            can_launch_desktop_apps: cfg!(windows),
            mode: self.runtime_mode.clone(),
            platform: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
        })
    }

    pub fn list_assets_v2(&self) -> Result<Vec<AssetRecord>, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.list_assets()?)
    }

    pub fn get_asset_v2(&self, id_or_variant: &str) -> Result<AssetRecord, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.get_asset(id_or_variant)?)
    }

    pub fn get_asset_graph_v2(&self, id_or_variant: &str) -> Result<AssetGraphResponse, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.get_asset_graph(id_or_variant)?)
    }

    pub fn create_ref_v2(
        &self,
        id_or_variant: &str,
        req: CreateRefV2Request,
    ) -> Result<RefRecord, ApiError> {
        let kind = RefKind::from_db_str(&req.kind).map_err(ApiError::bad_request)?;
        let engine = self.lock_engine()?;
        Ok(engine.create_ref(
            id_or_variant,
            kind,
            &req.name,
            &req.from_commit_id,
            req.is_protected,
        )?)
    }

    pub fn delete_ref_v2(
        &self,
        id_or_variant: &str,
        kind_str: &str,
        name: &str,
    ) -> Result<DeleteRefV2Response, ApiError> {
        let kind = RefKind::from_db_str(kind_str).map_err(ApiError::bad_request)?;
        let engine = self.lock_engine()?;
        let (asset_id, _) = engine.db().resolve_asset_ids(id_or_variant)?;
        engine.delete_ref(&asset_id, kind, name)?;
        Ok(DeleteRefV2Response {
            deleted: true,
            asset_id,
            kind: kind.as_str().to_string(),
            name: name.to_string(),
        })
    }

    pub fn create_commit_v2(
        &self,
        id_or_variant: &str,
        req: CreateCommitV2HttpRequest,
    ) -> Result<CreateCommitV2Result, ApiError> {
        let (asset_id, work_dir, child_variant_dirs) = {
            let engine = self.lock_engine()?;
            let db = engine.db();
            let (aid, opt_vid) = db.resolve_asset_ids(id_or_variant)?;
            let vid = opt_vid.ok_or_else(|| {
                ApiError::bad_request(format!("Asset {aid} has no associated variant"))
            })?;
            let variant = db.get_variant(&vid)?;
            let child_dirs = if req.source_dir.is_some() {
                HashSet::new()
            } else {
                collect_other_variant_dir_keys(db, &vid)?
            };
            let dir = req
                .source_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(variant.work_dir));
            (aid, dir, child_dirs)
        };

        if !work_dir.is_dir() {
            return Err(ApiError::bad_request(format!(
                "Commit source directory does not exist: {}",
                work_dir.display()
            )));
        }

        let mut files = collect_variant_snapshot_files(&work_dir, &child_variant_dirs)?;
        if let Some(ref inc) = req.include_paths {
            if !inc.is_empty() {
                let inc_set: HashSet<String> = inc
                    .iter()
                    .filter_map(|p| normalize_rel_path(p).ok())
                    .map(|p| p.to_ascii_lowercase())
                    .collect();
                files.retain(|f| inc_set.contains(&f.rel_path.to_ascii_lowercase()));
            }
        }
        if files.is_empty() {
            return Err(ApiError::bad_request(format!(
                "No trackable files found in {}",
                work_dir.display()
            )));
        }

        let pmx_stats = select_primary_pmx_from_inputs(&files)
            .and_then(|p| parse_pmx_summary_file(Path::new(&p.abs_source_path)).ok())
            .map(|summary| map_pmx_stats(&summary.stats));

        // Fast idempotency check before staging large files into CAS
        if let Some(ref key) = req.idempotency_key {
            let clean_key = key.trim();
            if !clean_key.is_empty() {
                let engine = self.lock_engine()?;
                let br_name = vault_core::v2_engine::validate_ref_name(
                    if req.branch_name.trim().is_empty() {
                        vault_core::DEFAULT_BRANCH
                    } else {
                        &req.branch_name
                    },
                )?;
                if let Some(existing_vid) =
                    engine.db().get_idempotent_commit(clean_key, &asset_id)?
                {
                    let commit = vault_core::v2_engine::build_commit_graph_node(
                        engine.db(),
                        engine.cas(),
                        &asset_id,
                        &existing_vid,
                    )?;
                    let branch_ref = engine
                        .db()
                        .get_ref(&asset_id, RefKind::Branch, &br_name)?
                        .ok_or_else(|| {
                            ApiError::not_found(format!("Branch '{br_name}' not found"))
                        })?;
                    return Ok(CreateCommitV2Result {
                        commit,
                        branch_ref,
                        idempotent_replay: true,
                        propagation_summary: None,
                    });
                }
            }
        }

        // Heavy hashing, M3 chunking, Zstd compression & verification happen 100% LOCK-FREE!
        let auto_propagate = req.auto_propagate_dependents.unwrap_or(true);
        let auto_index = req.auto_index_parts.unwrap_or(false);
        let mark_shadow_synced = req.mark_shadow_synced.unwrap_or(false);
        let synced_source_commit_id = req.synced_source_commit_id;
        let generate_glb_preview = req.generate_glb_preview.unwrap_or(false);
        let _io_read = self.acquire_storage_read()?;
        let cas = self.cas_snapshot()?;
        let empty_known = HashSet::new();
        let staged = stage_commit_v2_files(&cas, files, &empty_known)?;
        let settings = self.lock_settings()?.clone();

        let (res, has_blend) = {
            let engine = self.lock_engine()?;
            let mut res = engine.commit_staged_v2(
                CreateCommitV2Input {
                    asset_id: asset_id.clone(),
                    branch_name: req.branch_name,
                    expected_head_id: req.expected_head_id,
                    idempotency_key: req.idempotency_key,
                    version_label: req.version_label,
                    message: req.message,
                    is_release: req.is_release,
                    source_type: SourceType::Snapshot,
                    source_ref: None,
                    thumbnail_path: None,
                    pmx_stats,
                    files: Vec::new(),
                },
                staged,
            )?;

            if auto_index {
                let _ = index_parts_v2(
                    &engine,
                    &settings,
                    IndexPartsRequest {
                        commit_id: res.commit.id.clone(),
                        file_id: None,
                        include_blend: false,
                    },
                );
            }
            try_mark_shadow_synced_on_commit(
                &engine,
                &asset_id,
                &res.branch_ref.name,
                &res.commit.id,
                mark_shadow_synced,
                synced_source_commit_id,
            );
            if auto_propagate {
                res.propagation_summary = try_auto_propagate_after_commit(
                    &engine,
                    &settings,
                    &asset_id,
                    &res.branch_ref.name,
                );
            }
            let has_blend = engine
                .db()
                .list_version_files(&res.commit.id)
                .map(|list| list.iter().any(|f| f.role == FileRole::Blend))
                .unwrap_or(false);
            (res, has_blend)
        };

        if generate_glb_preview
            && has_blend
            && self.runtime_mode == "desktop"
            && crate::v2_assemblies::blender_available_on_host(&settings)
        {
            if let Err(err) = self.generate_commit_preview_glb_v2(
                &res.commit.id,
                GenerateCommitPreviewGlbRequest::default(),
            ) {
                tracing::warn!(
                    "Non-fatal GLB preview generation failed for commit {}: {}",
                    res.commit.id,
                    err.message
                );
            }
        }

        Ok(res)
    }

    pub fn preview_merge_v2(
        &self,
        req: MergePreviewV2Request,
    ) -> Result<MergePreviewResponse, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.preview_merge(
            &req.asset_id,
            &req.source_ref_or_commit,
            &req.target_branch,
        )?)
    }

    pub fn commit_merge_v2(&self, req: MergeCommitInput) -> Result<MergeCommitResult, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        let asset_hint = req.asset_id.clone();
        let res = engine.commit_merge(req)?;
        if let Ok((aid, _)) = engine.db().resolve_asset_ids(&asset_hint) {
            let _ = try_auto_propagate_after_commit(&engine, &settings, &aid, &res.target_branch);
        }
        Ok(res)
    }

    pub fn get_commit_manifest_v2(
        &self,
        commit_id: &str,
    ) -> Result<CommitManifestResponse, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.get_commit_manifest(commit_id)?)
    }

    /// Server-side lock-free commit integrity verification:
    /// snapshots only this commit's file targets under a sub-ms SQLite lock, then streams &
    /// recomputes BLAKE3 directly from CAS on disk with bounded parallelism (0 LAN download).
    pub fn verify_commit_v2(
        &self,
        commit_id: &str,
        req: CommitVerifyV2Request,
    ) -> Result<CommitVerifyReport, ApiError> {
        let mode = CommitVerifyMode::from_str_opt(req.mode.as_deref());
        let snapshot = {
            let engine = self.lock_engine()?;
            engine.snapshot_commit_verify_targets(commit_id, req.only_paths.as_deref())?
        };
        let cas = self.cas_snapshot()?;
        Ok(execute_commit_verify(&cas, snapshot, mode, req.concurrency))
    }

    /// Resolves a commit file strictly from CAS via unified `archive_reader` (100% offline-safe).
    pub fn open_commit_file_v2(
        &self,
        commit_id: &str,
        file_id: &str,
    ) -> Result<(VersionFile, ArchivedFileHandle), ApiError> {
        let engine = self.lock_engine()?;
        let ver = engine.db().get_version(commit_id)?;
        ensure_commit_materialized(&ver)?;
        let files = engine.db().list_version_files(commit_id)?;
        let vf = files
            .into_iter()
            .find(|f| f.id == file_id)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "File {file_id} does not belong to commit {commit_id}"
                ))
            })?;
        let handle = engine.open_archived_file(&vf.blake3_hash)?;
        let _ = engine.db().touch_blob_lru(&vf.blake3_hash, None);
        Ok((vf, handle))
    }

    pub fn create_download_plan_v2(
        &self,
        req: DownloadPlanRequest,
    ) -> Result<DownloadPlanResponse, ApiError> {
        let engine = self.lock_engine()?;
        let frozen = build_download_plan(&engine, req)?;
        let resp = frozen.response.clone();
        self.v2_registry.store_download_plan(frozen);
        Ok(resp)
    }

    pub fn execute_download_v2(
        &self,
        req: ExecuteDownloadRequest,
    ) -> Result<ExecuteDownloadResponse, ApiError> {
        let frozen = self.v2_registry.get_download_plan(&req.plan_id)?;

        // Phase 1: Pre-open CAS handles under a brief lock (0 file payload streaming!)
        let (handles, vault_root) = {
            let engine = self.lock_engine()?;
            let mut checked_commits = HashSet::new();
            let mut map = HashMap::with_capacity(frozen.response.entries.len());
            for entry in &frozen.response.entries {
                if checked_commits.insert(entry.commit_id.clone()) {
                    if let Ok(ver) = engine.db().get_version(&entry.commit_id) {
                        ensure_commit_materialized(&ver)?;
                    }
                }
                if !map.contains_key(&entry.blake3_hash) {
                    if let Ok(h) = engine.open_archived_file(&entry.blake3_hash) {
                        let _ = engine.db().touch_blob_lru(&entry.blake3_hash, None);
                        map.insert(entry.blake3_hash.clone(), h);
                    }
                }
            }
            (map, engine.vault_root().to_path_buf())
        };

        // Phase 2: Stream all files into ZIP64 / raw export & BLAKE3 hash 100% LOCK-FREE!
        let artifact = execute_download_plan_with_handles(&vault_root, &frozen, &handles)?;
        let resp = ExecuteDownloadResponse {
            download_id: artifact.download_id.clone(),
            plan_id: frozen.response.plan_id.clone(),
            status: "ready".to_string(),
            file_name: artifact.file_name.clone(),
            format: frozen.response.format.clone(),
            total_files: frozen.response.total_files,
            total_bytes: artifact.total_bytes,
            blake3_hash: artifact.blake3_hash.clone(),
            download_url: format!("/api/v2/downloads/{}/content", artifact.download_id),
            expires_at: artifact.expires_at_dt.to_rfc3339(),
        };
        self.v2_registry.store_artifact(artifact);
        Ok(resp)
    }

    pub fn get_download_artifact_v2(
        &self,
        download_id: &str,
    ) -> Result<ReadyDownloadArtifact, ApiError> {
        self.v2_registry.get_artifact(download_id)
    }

    pub fn create_restore_plan_v2(
        &self,
        req: RestorePlanRequest,
    ) -> Result<RestorePlanResponse, ApiError> {
        let engine = self.lock_engine()?;
        let frozen = build_restore_plan(&engine, req)?;
        let resp = frozen.response.clone();
        self.v2_registry.store_restore_plan(frozen);
        Ok(resp)
    }

    pub fn execute_restore_v2(
        &self,
        req: ExecuteRestoreV2Request,
    ) -> Result<ExecuteRestoreV2Response, ApiError> {
        let engine = self.lock_engine()?;
        let mut plan_resp = if let Some(ref pid) = req.plan_id {
            self.v2_registry.get_restore_plan(pid)?.response
        } else {
            let commit_id = req.commit_id.ok_or_else(|| {
                ApiError::bad_request("Either planId or commitId must be provided")
            })?;
            build_restore_plan(
                &engine,
                RestorePlanRequest {
                    asset_id: req.asset_id,
                    commit_id,
                    target_dir: req.target_dir,
                    mode: req.mode,
                    in_place: req.in_place,
                    create_safety_backup: req.create_safety_backup.unwrap_or(true),
                },
            )?
            .response
        };
        if let Some(backup_flag) = req.create_safety_backup {
            plan_resp.create_safety_backup = backup_flag;
        }
        execute_safe_restore(&engine, &plan_resp, req.backup_message)
    }

    // -------------------------------------------------------------------------
    // M3 / M3G Chunk Store, Global Storage Stats, Estimate, GC & Sync v2
    // -------------------------------------------------------------------------

    pub fn check_chunks_v2(&self, req: ChunkCheckRequest) -> Result<ChunkCheckResponse, ApiError> {
        let _io_read = self.acquire_storage_read()?;
        let cas = self.cas_snapshot()?;
        let mut existing_on_disk = Vec::new();
        let mut missing = Vec::new();
        let mut seen = HashSet::new();

        // Phase 1: Disk existence probes run 100% OUTSIDE `self.engine` lock!
        for raw_hash in &req.hashes {
            let h = raw_hash.trim().to_ascii_lowercase();
            if h.is_empty() || !seen.insert(h.clone()) {
                continue;
            }
            if let Some((_path, codec, stored_size)) = cas.locate_existing_chunk(&h)? {
                existing_on_disk.push((h, codec, stored_size));
            } else {
                missing.push(h);
            }
        }

        // Phase 2: Fast SQLite check to see if any on-disk orphan chunks need DB registration
        let missing_in_db: Vec<(String, vault_core::CompressionKind, u64)> =
            if existing_on_disk.is_empty() {
                Vec::new()
            } else {
                let engine = self.lock_engine()?;
                let mut orphans = Vec::new();
                for (h, codec, stored_size) in &existing_on_disk {
                    if engine.db().get_chunk(h)?.is_none() {
                        orphans.push((h.clone(), *codec, *stored_size));
                    }
                }
                orphans
            };

        // Phase 3: Only decompress orphans OUTSIDE lock, then register in tiny SQLite lock
        if !missing_in_db.is_empty() {
            let mut recovered = Vec::with_capacity(missing_in_db.len());
            for (h, codec, stored_size) in missing_in_db {
                let raw_size = cas
                    .read_chunk_bytes_verified(&h, Some(codec))
                    .map(|b| b.len() as u64)
                    .unwrap_or(stored_size);
                recovered.push((h, raw_size, stored_size, codec));
            }
            let engine = self.lock_engine()?;
            for (h, raw_size, stored_size, codec) in recovered {
                let _ = engine
                    .db()
                    .ensure_chunk_present(&h, raw_size, stored_size, codec);
            }
        }

        let existing: Vec<String> = existing_on_disk.into_iter().map(|(h, _, _)| h).collect();
        self.pin_cas_hashes(&existing);
        Ok(ChunkCheckResponse { existing, missing })
    }

    pub fn put_verified_chunk_v2(
        &self,
        expected_hash: &str,
        raw_data: &[u8],
        try_compress: bool,
    ) -> Result<PutChunkResponse, ApiError> {
        self.put_verified_chunk_v2_with_codec(expected_hash, raw_data, try_compress, None, None)
    }

    pub fn put_verified_chunk_v2_with_codec(
        &self,
        expected_hash: &str,
        data: &[u8],
        try_compress: bool,
        codec: Option<&str>,
        expected_raw_size: Option<u64>,
    ) -> Result<PutChunkResponse, ApiError> {
        self.put_verified_chunk_v2_with_codec_capped(
            expected_hash,
            data,
            try_compress,
            codec,
            expected_raw_size,
            None,
        )
    }

    /// Same as `put_verified_chunk_v2_with_codec`, plus an optional streaming decompression upper
    /// bound (`max_raw_bytes`) enforced mid-loop inside `vault-core` for `.zst` chunk payloads.
    pub fn put_verified_chunk_v2_with_codec_capped(
        &self,
        expected_hash: &str,
        data: &[u8],
        try_compress: bool,
        codec: Option<&str>,
        expected_raw_size: Option<u64>,
        max_raw_bytes: Option<u64>,
    ) -> Result<PutChunkResponse, ApiError> {
        // Phase 1: BLAKE3 verify (+ optional Zstd compress OR streaming Zstd verify) + atomic disk write 100% LOCK-FREE!
        let _io_read = self.acquire_storage_read()?;
        self.pin_cas_hashes([expected_hash]);
        let cas = self.cas_snapshot()?;
        let info = match codec.map(|c| c.trim().to_ascii_lowercase()).as_deref() {
            Some("zstd") => cas.put_chunk_precompressed_zstd_verified_capped(
                expected_hash,
                data,
                expected_raw_size,
                max_raw_bytes,
            )?,
            Some("") | Some("none") | Some("raw") | None => {
                if let Some(exp) = expected_raw_size {
                    if data.len() as u64 != exp {
                        return Err(ApiError::from(VaultError::CorruptChunk {
                            hash: expected_hash.trim().to_ascii_lowercase(),
                            reason: format!(
                                "Raw size mismatch: expected {exp}, got {}",
                                data.len()
                            ),
                        }));
                    }
                }
                cas.put_chunk_verified(expected_hash, data, try_compress)?
            }
            Some(other) => {
                return Err(ApiError::bad_request(format!(
                    "Unsupported X-Vault-Codec '{other}' (expected 'zstd' or 'none')"
                )));
            }
        };

        // Phase 2: Sub-millisecond SQLite metadata upsert ONLY
        let db_existed = {
            let engine = self.lock_engine()?;
            engine.db().ensure_chunk_present(
                &info.chunk_hash,
                info.raw_size,
                info.stored_size,
                info.codec,
            )?
        };
        let existed = info.deduplicated && db_existed;
        self.pin_cas_hashes([info.chunk_hash.as_str()]);
        Ok(PutChunkResponse {
            chunk_hash: info.chunk_hash,
            raw_size: info.raw_size,
            stored_size: info.stored_size,
            codec: info.codec.as_str().to_string(),
            existed,
        })
    }

    pub fn read_chunk_raw_v2(&self, chunk_hash: &str) -> Result<Vec<u8>, ApiError> {
        // 100% LOCK-FREE read + BLAKE3 verification directly from CAS!
        let cas = self.cas_snapshot()?;
        Ok(cas.read_chunk_bytes_verified(chunk_hash, None)?)
    }

    pub fn open_chunk_stream_reader_v2(
        &self,
        chunk_hash: &str,
    ) -> Result<vault_core::ArchivedStreamReader, ApiError> {
        let hash_lower = chunk_hash.trim().to_ascii_lowercase();
        let cas = self.cas_snapshot()?;
        let (path, codec, _stored_sz) = cas
            .locate_existing_chunk(&hash_lower)?
            .ok_or_else(|| ApiError::not_found(format!("Chunk not found: {hash_lower}")))?;
        let handle = vault_core::ArchivedFileHandle::from_whole_blob(hash_lower, 0, path, codec);
        Ok(handle.open_stream_reader()?)
    }

    pub fn read_archived_file_bytes_v2(&self, file_hash: &str) -> Result<Vec<u8>, ApiError> {
        let handle = {
            let engine = self.lock_engine()?;
            engine.open_archived_file(file_hash)?
        };
        Ok(handle.read_all()?)
    }

    pub fn sync_prepare_v2(&self, req: SyncPrepareRequest) -> Result<SyncPrepareResponse, ApiError> {
        let _io_read = self.acquire_storage_read()?;
        // Phase 1: Pure SQLite metadata snapshot (sub-millisecond, 0 disk I/O)
        let snap = {
            let engine = self.lock_engine()?;
            collect_sync_prepare_db_snapshot(&engine, &req)?
        };

        // Phase 2: All disk existence probes & orphan verification 100% LOCK-FREE!
        let cas = self.cas_snapshot()?;
        let (resp, orphans) = execute_sync_prepare_disk_checks(&cas, &req, snap)?;

        // Phase 3: Register any orphan chunks under a brief lock
        if !orphans.is_empty() {
            let engine = self.lock_engine()?;
            for (ch, raw_size, stored_size, codec) in orphans {
                let _ = engine
                    .db()
                    .ensure_chunk_present(&ch, raw_size, stored_size, codec);
            }
        }
        self.pin_cas_hashes(req.files.iter().map(|f| f.file_hash.as_str()));
        self.pin_cas_hashes(
            req.files
                .iter()
                .flat_map(|f| f.chunk_hashes.iter().map(String::as_str)),
        );
        Ok(resp)
    }

    pub fn sync_finalize_v2(
        &self,
        req: SyncFinalizeRequest,
    ) -> Result<SyncFinalizeResponse, ApiError> {
        let _io_read = self.acquire_storage_read()?;
        // Fast idempotency check + collect already-known chunked file_layouts before disk checks
        let existing_chunked = {
            let engine = self.lock_engine()?;
            if let Some(replay) = check_sync_finalize_idempotent(&engine, &req)? {
                return Ok(replay);
            }
            collect_existing_chunked_layouts(&engine, &req)
        };

        // Phase 1: Locate all blobs/chunks & single-pass verify newly uploaded chunked files 100% LOCK-FREE!
        let cas = self.cas_snapshot()?;
        let committed_hashes: Vec<String> = req
            .files
            .iter()
            .flat_map(|f| {
                std::iter::once(f.file_hash.clone())
                    .chain(f.chunks.iter().map(|c| c.chunk_hash.clone()))
            })
            .collect();
        let preverified =
            preverify_sync_finalize_files_with_existing(&cas, &req, &existing_chunked)?;

        // Phase 2: Commit manifest atomically inside fast SQLite transaction
        let engine = self.lock_engine()?;
        let res = handle_sync_finalize_preverified(&engine, req, preverified)?;
        self.unpin_cas_hashes(&committed_hashes);
        Ok(res)
    }

    pub fn storage_stats_v2(&self) -> Result<StorageStatsHttpResponse, ApiError> {
        // Phase 1: Pure SQLite aggregates under brief lock (0 directory walks!)
        let (s_db, total_chunks, copy_dirs, per_char) = {
            let engine = self.lock_engine()?;
            let s = engine.storage_stats_v2_db_part()?;
            let total_chunks = engine.db().count_total_file_chunks().unwrap_or(0);
            let copy_dirs: Vec<PathBuf> = engine
                .db()
                .list_working_copies(None)?
                .into_iter()
                .map(|wc| PathBuf::from(wc.local_dir))
                .collect();

            let mut per_char = Vec::with_capacity(s.per_character_breakdown.len());
            for c in &s.per_character_breakdown {
                let variant_count = engine
                    .db()
                    .count_character_variants(&c.character_id)
                    .unwrap_or(0);
                per_char.push(StorageCharacterBreakdownDto {
                    character_id: c.character_id.clone(),
                    character_name: c.character_name.clone(),
                    variant_count,
                    version_count: c.version_count,
                    file_count: c.file_count,
                    logical_bytes: c.logical_bytes,
                    unique_bytes: c.unique_file_bytes,
                    unique_file_bytes: c.unique_file_bytes,
                    stored_bytes: c.unique_file_bytes,
                });
            }
            (s, total_chunks, copy_dirs, per_char)
        };

        // Phase 2: All recursive directory walks (cache/, exports/, working_copies) 100% LOCK-FREE!
        let cas = self.cas_snapshot()?;
        let s = finalize_storage_stats_disk_usage(s_db, &cas);

        let mut workspace_copies_bytes: u64 = 0;
        for p in &copy_dirs {
            if p.is_dir() {
                for entry in WalkDir::new(p).follow_links(false).into_iter().flatten() {
                    if entry.file_type().is_file() {
                        if let Ok(m) = entry.metadata() {
                            workspace_copies_bytes += m.len();
                        }
                    }
                }
            }
        }

        Ok(StorageStatsHttpResponse {
            total_logical_bytes: s.total_logical_bytes,
            per_character_unique_sum_bytes: s.per_character_unique_bytes,
            per_character_unique_bytes: s.per_character_unique_bytes,
            global_unique_file_bytes: s.global_unique_file_bytes,
            cross_character_saved_bytes: s.cross_character_saved_bytes,
            global_unique_chunk_bytes: s.global_unique_chunk_raw_bytes,
            global_unique_chunk_raw_bytes: s.global_unique_chunk_raw_bytes,
            compressed_payload_bytes: s.compressed_payload_bytes,
            whole_blob_stored_bytes: s.whole_blob_stored_bytes,
            chunked_stored_bytes: s.chunked_stored_bytes,
            db_and_index_bytes: s.db_bytes,
            db_bytes: s.db_bytes,
            cache_bytes: s.cache_bytes,
            exports_bytes: s.exports_bytes,
            workspace_copies_bytes,
            total_vault_disk_bytes: s.total_vault_disk_bytes,
            total_files: s.total_files,
            unique_files: s.unique_files,
            total_chunks,
            unique_chunks: s.unique_chunks,
            whole_blob_files: s.whole_blob_files,
            chunked_files: s.chunked_files,
            dedup_ratio: s.dedup_ratio,
            per_character: per_char.clone(),
            per_character_breakdown: per_char,
            measured_at: chrono::Utc::now().to_rfc3339(),
            note: s.note,
        })
    }

    pub fn estimate_storage_v2(
        &self,
        mut req: StorageEstimateHttpRequest,
    ) -> Result<StorageEstimateHttpResponse, ApiError> {
        // Also support shorthand `paths` or `hashes` sent by frontend
        for p in &req.paths {
            let path = Path::new(p);
            if path.is_file() {
                if let Ok((h, sz)) = vault_core::CasStore::hash_file(path) {
                    req.files.push(vault_core::StorageEstimateFileInput {
                        rel_path: p.clone(),
                        blake3_hash: h,
                        raw_size: sz,
                        chunk_hashes: Vec::new(),
                    });
                }
            }
        }
        for h in &req.hashes {
            req.files.push(vault_core::StorageEstimateFileInput {
                rel_path: h.clone(),
                blake3_hash: h.clone(),
                raw_size: 0,
                chunk_hashes: Vec::new(),
            });
        }

        let engine = self.lock_engine()?;
        let core_req = vault_core::StorageEstimateRequest {
            files: req.files,
            commit_ids: req.commit_ids,
        };
        let r = engine.estimate_storage_v2(&core_req)?;
        let file_count = r.already_existing_files + r.missing_files;
        let dedup_ratio = if r.total_logical_bytes > 0 {
            r.already_stored_bytes as f64 / r.total_logical_bytes as f64
        } else {
            0.0
        };
        Ok(StorageEstimateHttpResponse {
            file_count,
            logical_bytes: r.total_logical_bytes,
            estimated_new_bytes: r.new_bytes_to_upload,
            dedup_ratio,
            total_logical_bytes: r.total_logical_bytes,
            already_stored_bytes: r.already_stored_bytes,
            new_bytes_to_upload: r.new_bytes_to_upload,
            already_existing_files: r.already_existing_files,
            missing_files: r.missing_files,
            already_existing_chunks: r.already_existing_chunks,
            missing_chunks: r.missing_chunks,
        })
    }

    pub fn gc_v2(&self, req: GcV2HttpRequest) -> Result<vault_core::GcV2Report, ApiError> {
        let _io_write = if !req.dry_run {
            Some(self.acquire_storage_write()?)
        } else {
            None
        };
        let pinned = self.active_pinned_hashes();
        let engine = self.lock_engine()?;
        Ok(engine.gc_v2_with_pins(req.dry_run, &pinned)?)
    }

    pub fn delete_versions_v2(
        &self,
        asset_id: &str,
        req: DeleteVersionsV2HttpRequest,
    ) -> Result<vault_core::DeleteVersionsReport, ApiError> {
        let _io_write = if !req.dry_run {
            Some(self.acquire_storage_write()?)
        } else {
            None
        };
        let pinned = self.active_pinned_hashes();
        let engine = self.lock_engine()?;
        let report = engine.delete_history_versions_with_pins(
            &vault_core::DeleteVersionsInput {
                asset_id: asset_id.to_string(),
                version_ids: req.version_ids,
                dry_run: req.dry_run,
                skip_protected: req.skip_protected,
                run_gc: req.run_gc,
            },
            &pinned,
        )?;
        Ok(report)
    }

    pub fn resolve_ai_ref_v2(&self, raw_ref: &str) -> Result<ResolvedAiRefResponse, ApiError> {
        let engine = self.lock_engine()?;
        core_resolve_ai_ref_v2(&engine, raw_ref)
    }

    // -------------------------------------------------------------------------
    // M2W Personal Workspace Operations
    // -------------------------------------------------------------------------

    pub fn list_workspaces_v2(&self) -> Result<Vec<WorkspaceSummaryDto>, ApiError> {
        let engine = self.lock_engine()?;
        let list = engine.db().list_workspaces()?;
        let mut out = Vec::with_capacity(list.len());
        for ws in list {
            let copies = engine.db().list_working_copies(Some(&ws.id))?;
            out.push(build_workspace_summary_dto(ws, copies.len() as u64));
        }
        Ok(out)
    }

    pub fn bind_or_fetch_workspace_v2(
        &self,
        req: BindOrFetchWorkspaceHttpRequest,
        remote_ctx: &vault_core::RemoteVerificationContext,
    ) -> Result<BindOrFetchWorkspaceHttpResponse, ApiError> {
        ensure_workspace_writable(&self.runtime_mode)?;
        let mode = match req.mode.as_deref() {
            Some(m) if !m.trim().is_empty() => m.trim().to_string(),
            _ => {
                if req.managed.unwrap_or(false) {
                    "fetch".to_string()
                } else {
                    "bind".to_string()
                }
            }
        };
        let engine = self.lock_engine()?;
        let (ws, _copy, status) = engine.bind_or_fetch_working_copy(
            vault_core::BindOrFetchInput {
                workspace_id: req.workspace_id,
                workspace_name: req.workspace_name,
                workspace_root: req.workspace_root,
                asset_id: req.asset_id,
                branch_name: req.branch_name,
                commit_id: req.commit_id,
                local_dir: req.local_dir,
                mode,
                include_paths: req.include_paths,
                scope: req.scope,
            },
            remote_ctx,
        )?;
        let copies = engine.db().list_working_copies(Some(&ws.id))?;
        let copy_dto = map_copy_status_dto(&engine, status);
        Ok(BindOrFetchWorkspaceHttpResponse {
            workspace: build_workspace_summary_dto(ws, copies.len() as u64),
            copy: copy_dto,
        })
    }

    pub fn get_workspace_status_v2(
        &self,
        ws_or_copy_id: &str,
        force_hash_verify: bool,
        remote_configured: bool,
        remote_reachable: bool,
        per_copy_ctxs: &HashMap<String, vault_core::RemoteVerificationContext>,
    ) -> Result<WorkspaceStatusHttpResponse, ApiError> {
        let engine = self.lock_engine()?;
        let (ws, copies_raw) = if let Ok(w) = engine.db().get_workspace(ws_or_copy_id) {
            let c = engine.db().list_working_copies(Some(&w.id))?;
            (w, c)
        } else if let Ok(wc) = engine.db().get_working_copy(ws_or_copy_id) {
            let w = engine.db().get_workspace(&wc.workspace_id)?;
            let c = engine.db().list_working_copies(Some(&w.id))?;
            (w, c)
        } else {
            return Err(ApiError::not_found(format!(
                "Workspace or working copy not found: {ws_or_copy_id}"
            )));
        };

        let fallback_ctx = vault_core::RemoteVerificationContext {
            remote_configured,
            remote_reachable,
            remote_head_id: None,
            nas_base_commit_verified: false,
            nas_verify_error: None,
        };

        let mut copies_dto = Vec::with_capacity(copies_raw.len());
        let mut all_outbox = Vec::new();
        let mut all_shelves = Vec::new();
        let mut last_verified_at: Option<String> = None;

        for wc in copies_raw {
            let copy_ctx = per_copy_ctxs.get(&wc.id).unwrap_or(&fallback_ctx);
            let st = engine.get_workspace_status(&wc.id, force_hash_verify, copy_ctx)?;
            if last_verified_at.is_none() {
                last_verified_at = st.copy.last_verified_at.clone();
            }
            all_outbox.extend(st.outbox.clone());
            for sh in &st.shelves {
                all_shelves.push(map_shelf_dto(sh.clone()));
            }
            copies_dto.push(map_copy_status_dto(&engine, st));
        }

        let copy_count = copies_dto.len() as u64;
        Ok(WorkspaceStatusHttpResponse {
            workspace: build_workspace_summary_dto(ws, copy_count),
            copies: copies_dto,
            outbox: all_outbox,
            shelves: all_shelves,
            nas_reachable: !remote_configured || remote_reachable,
            last_verified_at,
        })
    }

    pub fn resolve_workspace_copies_meta(
        &self,
        ws_or_copy_id: &str,
    ) -> Result<Vec<vault_core::WorkingCopyRecord>, ApiError> {
        let engine = self.lock_engine()?;
        if let Ok(w) = engine.db().get_workspace(ws_or_copy_id) {
            return Ok(engine.db().list_working_copies(Some(&w.id))?);
        }
        if let Ok(wc) = engine.db().get_working_copy(ws_or_copy_id) {
            return Ok(engine.db().list_working_copies(Some(&wc.workspace_id))?);
        }
        Err(ApiError::not_found(format!(
            "Workspace or working copy not found: {ws_or_copy_id}"
        )))
    }

    pub fn list_copy_ids_for_outbox(
        &self,
        copy_id_or_ws: &str,
    ) -> Result<Vec<String>, ApiError> {
        let engine = self.lock_engine()?;
        if let Ok(w) = engine.db().get_workspace(copy_id_or_ws) {
            let copies = engine.db().list_working_copies(Some(&w.id))?;
            return Ok(copies.into_iter().map(|c| c.id).collect());
        }
        let wc = engine.db().get_working_copy(copy_id_or_ws)?;
        Ok(vec![wc.id])
    }

    pub fn resolve_working_copy_meta(
        &self,
        ws_or_copy_id: &str,
        explicit_copy_id: Option<&str>,
    ) -> Result<vault_core::WorkingCopyRecord, ApiError> {
        let engine = self.lock_engine()?;
        let target = explicit_copy_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ws_or_copy_id);
        Ok(engine.db().get_working_copy(target)?)
    }

    pub fn plan_workspace_action_v2(
        &self,
        ws_or_copy_id: &str,
        req: WorkspaceActionPlanHttpRequest,
        remote_ctx: &vault_core::RemoteVerificationContext,
    ) -> Result<WorkspacePlanHttpResponse, ApiError> {
        ensure_workspace_writable(&self.runtime_mode)?;
        let target = req
            .copy_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ws_or_copy_id);
        let engine = self.lock_engine()?;
        let core_plan = engine.build_workspace_action_plan(
            target,
            vault_core::PlanWorkspaceActionInput {
                action: req.action,
                target_branch: req.target_branch,
                target_commit_id: req.target_commit_id,
                selected_paths: req.selected_paths,
                include_paths: req.include_paths,
                scope: req.scope,
            },
            remote_ctx,
        )?;
        let dto = map_workspace_plan_dto(&engine, &core_plan, remote_ctx)?;
        self.workspace_plans.store(FrozenWorkspacePlan {
            core_plan,
            dto: dto.clone(),
            expires_at: chrono::Utc::now() + chrono::Duration::minutes(15),
        });
        Ok(dto)
    }

    pub fn get_frozen_workspace_plan(&self, plan_id: &str) -> Result<FrozenWorkspacePlan, ApiError> {
        self.workspace_plans.get(plan_id)
    }

    pub fn apply_workspace_plan_v2(
        &self,
        req: WorkspaceApplyHttpRequest,
        remote_ctx: &vault_core::RemoteVerificationContext,
    ) -> Result<WorkspaceApplyHttpResponse, ApiError> {
        ensure_workspace_writable(&self.runtime_mode)?;
        let frozen = self.workspace_plans.get(&req.plan_id)?;
        let engine = self.lock_engine()?;
        let res = engine.apply_workspace_action_plan(&frozen.core_plan, remote_ctx)?;
        Ok(WorkspaceApplyHttpResponse {
            plan_id: res.plan_id,
            copy_id: res.copy_id,
            action: res.action,
            applied_files: res.applied_files,
            skipped_files: res.skipped_files,
            net_bytes_freed: res.net_bytes_freed,
            bytes_written: res.bytes_written,
            new_base_commit_id: res.new_base_commit_id,
            new_branch_name: res.new_branch_name,
            warnings: res.status.warnings,
        })
    }

    pub fn submit_workspace_changes_local_v2(
        &self,
        ws_or_copy_id: &str,
        req: WorkspaceSubmitHttpRequest,
        remote_ctx: &vault_core::RemoteVerificationContext,
    ) -> Result<(String, WorkspaceSubmitHttpResponse), ApiError> {
        ensure_workspace_writable(&self.runtime_mode)?;
        let target = req
            .copy_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ws_or_copy_id);
        let mut deleted_paths = req.deleted_paths;
        deleted_paths.extend(req.explicit_deletes);
        let selected_count = req.selected_paths.len() as u64;

        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        let res = engine.submit_workspace_changes(
            target,
            vault_core::WorkspaceSubmitInput {
                selected_paths: req.selected_paths,
                deleted_paths,
                renamed_paths: req.renamed_paths,
                branch_name: req.branch_name,
                message: req.message,
                version_label: req.version_label,
                is_release: req.is_release,
                idempotency_key: req.idempotency_key,
                push_to_nas: req.push_to_nas,
                remote_url: req.remote_url,
                api_token: req.api_token,
            },
            remote_ctx,
            |db, cas, path| vault_core::storage_v2::store_file_default_chunked(db, cas, path),
        )?;

        if !res.idempotent_replay {
            let _ = try_auto_propagate_after_commit(
                &engine,
                &settings,
                &res.commit.asset_id,
                &res.commit.branch_name,
            );
        }

        let total_files = res.commit.file_count;
        let baseline_reused = total_files.saturating_sub(selected_count);
        let copy_id = res.outbox.copy_id.clone();
        Ok((
            copy_id,
            WorkspaceSubmitHttpResponse {
                commit_id: res.commit.id,
                version_label: res.commit.version_label,
                branch_name: res.commit.branch_name,
                outbox_id: res.outbox.id,
                outbox_status: res.outbox.status,
                total_files,
                baseline_reused_count: baseline_reused,
                modified_committed_count: selected_count,
                uploaded_bytes: 0,
                idempotent_replay: res.idempotent_replay,
                remaining_modified_count: res.remaining_modified_count,
                error_code: res.outbox.error_code,
                error_message: res.outbox.error_message,
            },
        ))
    }

    pub fn list_shelves_v2(&self, ws_or_copy_id: &str) -> Result<Vec<ShelfEntryDto>, ApiError> {
        let engine = self.lock_engine()?;
        if let Ok(wc) = engine.db().get_working_copy(ws_or_copy_id) {
            return Ok(engine
                .db()
                .list_shelves(Some(&wc.id))?
                .into_iter()
                .map(map_shelf_dto)
                .collect());
        }
        let copies = engine.db().list_working_copies(Some(ws_or_copy_id))?;
        let mut out = Vec::new();
        for wc in copies {
            for s in engine.db().list_shelves(Some(&wc.id))? {
                out.push(map_shelf_dto(s));
            }
        }
        Ok(out)
    }

    pub fn create_shelf_v2(
        &self,
        ws_or_copy_id: &str,
        req: CreateShelfHttpRequest,
        remote_ctx: &vault_core::RemoteVerificationContext,
    ) -> Result<ShelfEntryDto, ApiError> {
        ensure_workspace_writable(&self.runtime_mode)?;
        let target = req
            .copy_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ws_or_copy_id);
        let engine = self.lock_engine()?;
        let sh = engine.create_shelf(
            target,
            vault_core::CreateShelfInput {
                name: req.name,
                message: req.message,
                selected_paths: req.selected_paths,
                revert_after_shelf: req.revert_after_shelf,
            },
            remote_ctx,
        )?;
        Ok(map_shelf_dto(sh))
    }

    pub fn apply_shelf_v2(
        &self,
        ws_or_copy_id: &str,
        shelf_id: &str,
        req: ApplyShelfHttpRequest,
        remote_ctx: &vault_core::RemoteVerificationContext,
    ) -> Result<ApplyShelfHttpResponse, ApiError> {
        ensure_workspace_writable(&self.runtime_mode)?;
        let engine = self.lock_engine()?;
        let shelf = engine.db().get_shelf(shelf_id)?;
        let applied_files = shelf.files.len() as u64;
        let copy_id = if engine.db().get_working_copy(ws_or_copy_id).is_ok() {
            ws_or_copy_id.to_string()
        } else {
            shelf.copy_id.clone()
        };
        let st = engine.apply_shelf(&copy_id, shelf_id, req.drop_after_apply, remote_ctx)?;
        Ok(ApplyShelfHttpResponse {
            applied_files,
            warnings: st.warnings,
        })
    }

    pub fn delete_shelf_v2(&self, shelf_id: &str) -> Result<bool, ApiError> {
        ensure_workspace_writable(&self.runtime_mode)?;
        let engine = self.lock_engine()?;
        engine.db().delete_shelf(shelf_id)?;
        Ok(true)
    }

    pub fn get_copy_and_outbox(
        &self,
        copy_id_or_ws: &str,
    ) -> Result<(vault_core::WorkingCopyRecord, Vec<vault_core::OutboxRecord>), ApiError> {
        let engine = self.lock_engine()?;
        let wc = engine.db().get_working_copy(copy_id_or_ws)?;
        let ob = engine.db().list_outbox(Some(&wc.id))?;
        Ok((wc, ob))
    }

    pub fn update_outbox_entry(
        &self,
        outbox_id: &str,
        status: &str,
        error_code: Option<&str>,
        error_message: Option<&str>,
        increment_attempts: bool,
    ) -> Result<vault_core::OutboxRecord, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.db().update_outbox_status(
            outbox_id,
            status,
            error_code,
            error_message,
            increment_attempts,
        )?)
    }

    pub fn mark_copy_remote_head(
        &self,
        copy_id: &str,
        remote_head_id: Option<&str>,
    ) -> Result<(), ApiError> {
        let engine = self.lock_engine()?;
        let now = chrono::Utc::now().to_rfc3339();
        let _ = engine.db().update_working_copy_state(
            copy_id,
            None,
            None,
            Some(remote_head_id),
            None,
            Some(Some(&now)),
        )?;
        Ok(())
    }

    pub fn build_v2_sync_bundle(
        &self,
        commit_id: &str,
        branch_name: &str,
        expected_head_id: Option<String>,
        idempotency_key: Option<String>,
    ) -> Result<V2SyncBundle, ApiError> {
        let engine = self.lock_engine()?;
        let ver = engine.db().get_version(commit_id)?;
        let (asset_id, _) = engine.db().resolve_asset_ids(&ver.variant_id)?;
        let summary = engine.db().get_variant_summary(&ver.variant_id)?;
        let parents = engine.db().list_commit_parents(commit_id)?;
        let files = engine.db().list_version_files(commit_id)?;

        let mut prepare_files = Vec::with_capacity(files.len());
        let mut finalize_files = Vec::with_capacity(files.len());
        let mut chunked_file_hashes = HashSet::new();
        let mut chunk_raw_sizes = HashMap::new();
        let mut file_raw_sizes = HashMap::new();
        let mut label_by_hash = HashMap::new();

        for vf in &files {
            let fh_lower = vf.blake3_hash.to_ascii_lowercase();
            file_raw_sizes.entry(fh_lower.clone()).or_insert(vf.raw_size);
            label_by_hash
                .entry(fh_lower.clone())
                .or_insert_with(|| vf.rel_path.clone());

            let layout = engine.db().get_file_layout(&vf.blake3_hash)?;
            let is_chunked = layout
                .as_ref()
                .map(|l| l.layout_kind == vault_core::LayoutKind::Chunked)
                .unwrap_or(false);
            let chunks = if is_chunked {
                chunked_file_hashes.insert(fh_lower.clone());
                engine.db().list_file_chunks(&vf.blake3_hash)?
            } else {
                Vec::new()
            };
            let total_chunks_for_file = chunks.len();
            for c in &chunks {
                let ch_lower = c.chunk_hash.to_ascii_lowercase();
                chunk_raw_sizes.entry(ch_lower.clone()).or_insert(c.raw_size);
                label_by_hash.entry(ch_lower).or_insert_with(|| {
                    format!(
                        "{} (#{}/{})",
                        vf.rel_path,
                        c.ordinal + 1,
                        total_chunks_for_file
                    )
                });
            }
            let chunk_hashes: Vec<String> = chunks.iter().map(|c| c.chunk_hash.clone()).collect();
            prepare_files.push(serde_json::json!({
                "relPath": vf.rel_path,
                "fileHash": vf.blake3_hash,
                "rawSize": vf.raw_size,
                "chunkHashes": chunk_hashes,
            }));
            let finalize_chunks: Vec<serde_json::Value> = chunks
                .iter()
                .map(|c| {
                    serde_json::json!({
                        "ordinal": c.ordinal,
                        "offset": c.offset,
                        "chunkHash": c.chunk_hash,
                        "rawSize": c.raw_size,
                    })
                })
                .collect();
            finalize_files.push(serde_json::json!({
                "relPath": vf.rel_path,
                "role": vf.role,
                "fileHash": vf.blake3_hash,
                "rawSize": vf.raw_size,
                "mtime": vf.mtime,
                "layoutKind": if is_chunked { "chunked" } else { "whole_blob" },
                "chunkerId": layout.and_then(|l| l.chunker_id),
                "chunks": finalize_chunks,
            }));
        }

        let asset_kind = engine
            .db()
            .get_asset_record(&asset_id)
            .ok()
            .map(|a| a.kind)
            .unwrap_or_else(|| "model".to_string());

        let finalize_payload = serde_json::json!({
            "characterName": summary.character_name,
            "skinName": summary.skin_name,
            "variantName": summary.name,
            "variantWorkDir": summary.work_dir,
            "variantTags": summary.tags,
            "assetId": asset_id,
            "assetKind": asset_kind,
            "commitId": ver.id,
            "parentCommitIds": parents,
            "branchName": branch_name,
            "expectedHeadId": expected_head_id,
            "idempotencyKey": idempotency_key,
            "versionLabel": ver.version_label,
            "message": ver.message,
            "isRelease": ver.is_release,
            "pmxStats": ver.pmx_stats,
            "thumbnailPath": ver.thumbnail_path.or(summary.thumbnail_path),
            "createdAt": ver.created_at,
            "files": finalize_files,
        });

        Ok(V2SyncBundle {
            asset_id,
            branch_name: branch_name.to_string(),
            parent_commit_ids: parents,
            total_files: files.len() as u64,
            prepare_files,
            finalize_payload,
            chunked_file_hashes,
            chunk_raw_sizes,
            file_raw_sizes,
            label_by_hash,
        })
    }

    // -------------------------------------------------------------------------
    // M4L Read-Only Analysis & PMX+VMD Compatibility
    // -------------------------------------------------------------------------

    pub fn analyze_commit_file_v2(
        &self,
        commit_id: &str,
        file_id: &str,
    ) -> Result<FileAnalysisResponse, ApiError> {
        let engine = self.lock_engine()?;
        analyze_commit_file_v2(&engine, commit_id, file_id)
    }

    pub fn preview_compatibility_v2(
        &self,
        req: CompatibilityPreviewRequest,
    ) -> Result<CompatibilityPreviewResponse, ApiError> {
        let engine = self.lock_engine()?;
        preview_compatibility_v2(&engine, req)
    }

    // -------------------------------------------------------------------------
    // Wave 3: M4 Parts Index, Slot Registry & L2 Extraction
    // -------------------------------------------------------------------------

    pub fn get_part_slots_v2(&self) -> Result<PartSlotRegistryResponse, ApiError> {
        let engine = self.lock_engine()?;
        get_part_slots_v2(&engine)
    }

    pub fn save_part_slots_v2(
        &self,
        req: UpdatePartSlotsRequest,
    ) -> Result<PartSlotRegistryResponse, ApiError> {
        let engine = self.lock_engine()?;
        save_part_slots_v2(&engine, req)
    }

    pub fn index_parts_v2(&self, req: IndexPartsRequest) -> Result<IndexPartsResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        index_parts_v2(&engine, &settings, req)
    }

    pub fn search_parts_v2(
        &self,
        query: SearchPartsQuery,
    ) -> Result<Vec<vault_core::PartWardrobeItem>, ApiError> {
        let engine = self.lock_engine()?;
        search_parts_v2(&engine, query)
    }

    pub fn update_part_binding_v2(
        &self,
        part_id: &str,
        input: vault_core::UpdatePartBindingInput,
    ) -> Result<vault_core::PartWardrobeItem, ApiError> {
        let engine = self.lock_engine()?;
        update_part_binding_v2(&engine, part_id, input)
    }

    pub fn extract_part_v2(
        &self,
        part_id: &str,
        req: ExtractPartRequest,
    ) -> Result<ExtractPartResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        extract_part_v2(&engine, &settings, part_id, req)
    }

    // -------------------------------------------------------------------------
    // Wave 3: M5 Motion, Audio & Performance Studio
    // -------------------------------------------------------------------------

    pub fn get_media_tracks_v2(
        &self,
        asset_or_commit_id: &str,
    ) -> Result<MediaTracksResponse, ApiError> {
        let engine = self.lock_engine()?;
        get_media_tracks_v2(&engine, asset_or_commit_id, self.runtime_mode == "desktop")
    }

    pub fn preview_audio_pairings_v2(
        &self,
        req: PreviewAudioPairingsRequest,
    ) -> Result<Vec<AudioPairingCandidateDto>, ApiError> {
        self.require_preview_client()?;
        let engine = self.lock_engine()?;
        preview_audio_pairings_v2(&engine, req)
    }

    pub fn save_media_tracks_v2(
        &self,
        asset_or_commit_id: &str,
        req: SaveMediaTracksRequest,
    ) -> Result<SaveMediaTracksResponse, ApiError> {
        let engine = self.lock_engine()?;
        save_media_tracks_v2(&engine, asset_or_commit_id, req)
    }

    pub fn get_audio_info_v2(
        &self,
        commit_id: &str,
        file_id: &str,
    ) -> Result<AudioInfoResponse, ApiError> {
        self.require_preview_client()?;
        let engine = self.lock_engine()?;
        get_audio_info_v2(&engine, commit_id, file_id)
    }

    // -------------------------------------------------------------------------
    // Wave 3: M6 Interactive 3D Preview & Diff
    // -------------------------------------------------------------------------

    pub fn get_preview_3d_v2(
        &self,
        commit_id: &str,
        query: Preview3dQuery,
    ) -> Result<Preview3dResponse, ApiError> {
        self.require_preview_client()?;
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        get_commit_preview_3d_v2(&engine, &settings, commit_id, query)
    }

    /// HEADLESS-SAFE: Lists PMX/`.blend` preview sources, GLB sidecar availability,
    /// linked PMX export shadow branches, and upstream source info.
    pub fn get_commit_preview_sources_v2(
        &self,
        commit_id: &str,
    ) -> Result<CommitPreviewSourcesResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let can_gen = self.runtime_mode == "desktop"
            && crate::v2_assemblies::blender_available_on_host(&settings);
        let engine = self.lock_engine()?;
        get_commit_preview_sources_v2(&engine, can_gen, commit_id)
    }

    /// Desktop-only: Generates (or returns cached) CAS-backed `.glb` preview sidecar for a commit's `.blend`.
    pub fn generate_commit_preview_glb_v2(
        &self,
        commit_id: &str,
        req: GenerateCommitPreviewGlbRequest,
    ) -> Result<GeneratePreviewGlbResponse, ApiError> {
        self.require_preview_client()?;
        let settings = self.lock_settings()?.clone();
        let force = req.force.unwrap_or(false);

        // Phase 1: Brief lock to check cache & open source/texture handles
        let staged_input = {
            let engine = self.lock_engine()?;
            let _ver = engine.db().get_version(commit_id)?;
            let files = engine.db().list_version_files(commit_id)?;
            let target_vf = if let Some(fid) = req
                .file_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                files
                    .iter()
                    .find(|f| f.role == FileRole::Blend && (f.id == fid || f.rel_path == fid))
                    .ok_or_else(|| {
                        ApiError::not_found(format!(
                            "Blend file '{fid}' not found in commit {commit_id}"
                        ))
                    })?
            } else {
                select_primary_blend_vf(&files).ok_or_else(|| {
                    ApiError::not_found(format!("No .blend file found in commit {commit_id}"))
                })?
            };

            let file_name = Path::new(&target_vf.rel_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&target_vf.rel_path)
                .to_string();

            if !force {
                if let Some(rec) = engine.get_blob_preview_glb(&target_vf.blake3_hash)? {
                    if is_blob_present_in_cas(&engine, &rec.glb_blake3_hash) {
                        return Ok(GeneratePreviewGlbResponse {
                            commit_id: commit_id.to_string(),
                            file_id: target_vf.id.clone(),
                            file_name,
                            generated: false,
                            cached: true,
                            preview: glb_record_to_meta(true, &rec),
                        });
                    }
                }
            }

            let blend_handle = engine.open_archived_file(&target_vf.blake3_hash)?;
            let mut texture_handles = Vec::new();
            for tf in &files {
                if tf.role == FileRole::Texture {
                    if let Ok(th) = engine.open_archived_file(&tf.blake3_hash) {
                        texture_handles.push((tf.rel_path.clone(), th));
                    }
                }
            }
            StagedBlendExportInput {
                file_id: target_vf.id.clone(),
                rel_path: target_vf.rel_path.clone(),
                file_name,
                source_blake3_hash: target_vf.blake3_hash.clone(),
                blend_handle,
                texture_handles,
            }
        };

        // Phase 2: 100% lock-free staging, Python Blender GLB export, magic verification & CAS storage
        let _io_read = self.acquire_storage_read()?;
        let artifact = run_staged_blend_glb_export(&settings, &staged_input, &req)?;
        let cas = self.cas_snapshot()?;
        let stored = cas.put_file(&artifact.out_glb_path)?;
        self.pin_cas_hashes([stored.blake3_hash.as_str()]);

        // Phase 3: Brief lock to register CAS blob + `blob_preview_glbs` sidecar metadata
        let rec = {
            let engine = self.lock_engine()?;
            engine.db().ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )?;
            engine.upsert_blob_preview_glb(
                &staged_input.source_blake3_hash,
                &stored.blake3_hash,
                artifact.vertex_count,
                artifact.face_count,
                artifact.file_size,
                &artifact.generator,
            )?
        };

        Ok(GeneratePreviewGlbResponse {
            commit_id: commit_id.to_string(),
            file_id: staged_input.file_id,
            file_name: staged_input.file_name,
            generated: true,
            cached: false,
            preview: glb_record_to_meta(true, &rec),
        })
    }

    /// HEADLESS-SAFE: Returns CAS-backed GLB preview sidecar metadata for a `.blend` BLAKE3 hash.
    pub fn get_blob_preview_glb_v2(&self, source_hash: &str) -> Result<BlobPreviewGlbDto, ApiError> {
        let clean = source_hash.trim().to_ascii_lowercase();
        if !is_valid_blake3_hex(&clean) {
            return Err(ApiError::bad_request(format!(
                "Invalid source BLAKE3 hash: '{source_hash}'"
            )));
        }
        let engine = self.lock_engine()?;
        let rec = engine
            .get_blob_preview_glb(&clean)?
            .ok_or_else(|| ApiError::not_found("No GLB preview sidecar found for this hash"))?;
        if !is_blob_present_in_cas(&engine, &rec.glb_blake3_hash) {
            return Err(ApiError::not_found(
                "GLB preview sidecar record exists but CAS blob is missing",
            ));
        }
        Ok(glb_record_to_dto(&rec, true))
    }

    /// HEADLESS-SAFE: Verifies streamed GLB temp file (magic, size <= 128 MiB, optional BLAKE3 match),
    /// stores into CAS lock-free, pins briefly, and upserts `blob_preview_glbs`.
    pub fn put_verified_blob_preview_glb_file_v2(
        &self,
        source_hash: &str,
        tmp_path: &Path,
        expected_glb_hash: Option<&str>,
        vertex_count: u64,
        face_count: u64,
        generator: &str,
    ) -> Result<BlobPreviewGlbDto, ApiError> {
        let clean_source = source_hash.trim().to_ascii_lowercase();
        if !is_valid_blake3_hex(&clean_source) {
            return Err(ApiError::bad_request(format!(
                "Invalid source BLAKE3 hash: '{source_hash}'"
            )));
        }
        let file_size = verify_glb_magic_file(tmp_path)?;
        let (actual_glb_hash, _) = CasStore::hash_file(tmp_path)?;
        if let Some(exp) = expected_glb_hash.map(str::trim).filter(|s| !s.is_empty()) {
            let exp_lower = exp.to_ascii_lowercase();
            if !is_valid_blake3_hex(&exp_lower) {
                return Err(ApiError::bad_request(format!(
                    "Invalid X-Vault-Glb-Hash header: '{exp}'"
                )));
            }
            if exp_lower != actual_glb_hash {
                return Err(ApiError::bad_request(format!(
                    "GLB BLAKE3 hash mismatch: expected {exp_lower}, got {actual_glb_hash}"
                )));
            }
        }

        let _io_read = self.acquire_storage_read()?;
        self.pin_cas_hashes([actual_glb_hash.as_str()]);
        let cas = self.cas_snapshot()?;
        let info = cas.put_blob_file_verified(&actual_glb_hash, tmp_path, false, Some(file_size))?;

        let (db_existed, rec) = {
            let engine = self.lock_engine()?;
            let db_existed = engine.db().ensure_blob_present(
                &info.blake3_hash,
                info.raw_size,
                info.stored_size,
                info.compression,
            )?;
            let rec = engine.upsert_blob_preview_glb(
                &clean_source,
                &info.blake3_hash,
                vertex_count,
                face_count,
                file_size,
                generator,
            )?;
            (db_existed, rec)
        };
        self.pin_cas_hashes([info.blake3_hash.as_str()]);
        Ok(glb_record_to_dto(&rec, info.deduplicated && db_existed))
    }

    pub fn list_local_blend_preview_glbs_for_version(
        &self,
        version_id: &str,
    ) -> Result<Vec<vault_core::BlobPreviewGlbRecord>, ApiError> {
        let engine = self.lock_engine()?;
        let files = engine.db().list_version_files(version_id)?;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for f in files {
            if f.role != FileRole::Blend {
                continue;
            }
            let h = f.blake3_hash.to_ascii_lowercase();
            if !seen.insert(h.clone()) {
                continue;
            }
            if let Some(rec) = engine.get_blob_preview_glb(&h)? {
                if is_blob_present_in_cas(&engine, &rec.glb_blake3_hash) {
                    out.push(rec);
                }
            }
        }
        Ok(out)
    }

    pub fn record_synced_blob_preview_glb(
        &self,
        source_hash: &str,
        glb_hash: &str,
        vertex_count: u64,
        face_count: u64,
        file_size: u64,
        generator: &str,
    ) -> Result<vault_core::BlobPreviewGlbRecord, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.upsert_blob_preview_glb(
            source_hash,
            glb_hash,
            vertex_count,
            face_count,
            file_size,
            generator,
        )?)
    }

    // Enforce before resolving a commit, reading the cache, or starting Blender.
    fn require_preview_client(&self) -> Result<(), ApiError> {
        if self.runtime_mode != "desktop" {
            return Err(ApiError::forbidden(
                "仅允许在客户端计算预览。请更新网页，使用版本清单与原始文件在本机预览。",
            ));
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Wave 3: M7 + M8 + M9 Outfit Assembly, Adaptations & Jobs
    // -------------------------------------------------------------------------

    pub fn resolve_assembly_v2(
        &self,
        req: ResolveAssemblyRequest,
    ) -> Result<ResolveAssemblyResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        resolve_assembly_v2(&engine, &settings, req)
    }

    pub fn save_assembly_v2(
        &self,
        req: SaveAssemblyRequest,
    ) -> Result<SaveAssemblyResponse, ApiError> {
        let engine = self.lock_engine()?;
        save_assembly_v2(&engine, req)
    }

    pub fn build_assembly_v2(
        &self,
        req: BuildAssemblyRequest,
    ) -> Result<BuildAssemblyResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        build_assembly_v2(
            &engine,
            &settings,
            &self.v2_registry,
            &self.job_cancel,
            &self.runtime_mode,
            req,
        )
    }

    pub fn verify_commit_assembly_v2(
        &self,
        commit_id: &str,
        req: VerifyCommitAssemblyRequest,
    ) -> Result<vault_core::AssemblyConsistencyReport, ApiError> {
        self.require_preview_client()?;
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        verify_commit_assembly_v2(&engine, &settings, commit_id, req)
    }

    pub fn create_adaptation_v2(
        &self,
        req: CreateAdaptationRequest,
    ) -> Result<CreateAdaptationResponse, ApiError> {
        let engine = self.lock_engine()?;
        create_adaptation_v2(&engine, req)
    }

    pub fn list_jobs_v2(&self, limit: Option<usize>) -> Result<Vec<JobStatusDto>, ApiError> {
        let engine = self.lock_engine()?;
        list_jobs_v2(&engine, limit.unwrap_or(50))
    }

    pub fn get_job_v2(&self, job_id: &str) -> Result<JobStatusDto, ApiError> {
        let engine = self.lock_engine()?;
        get_job_v2(&engine, job_id)
    }

    pub fn cancel_job_v2(&self, job_id: &str) -> Result<JobStatusDto, ApiError> {
        let engine = self.lock_engine()?;
        cancel_job_v2(&engine, &self.job_cancel, job_id)
    }

    pub fn list_saved_assemblies_v2(
        &self,
    ) -> Result<Vec<vault_core::SavedAssemblySummary>, ApiError> {
        let engine = self.lock_engine()?;
        list_saved_assemblies_v2(&engine)
    }

    // -------------------------------------------------------------------------
    // Parts-Driven Composable Branches & Auto-Propagation
    // -------------------------------------------------------------------------

    pub fn list_branch_compositions_v2(
        &self,
        asset_id: &str,
    ) -> Result<BranchCompositionsListResponse, ApiError> {
        let engine = self.lock_engine()?;
        list_branch_compositions_v2(&engine, asset_id)
    }

    pub fn upsert_branch_composition_v2(
        &self,
        asset_id: &str,
        req: vault_core::UpsertBranchCompositionInput,
    ) -> Result<UpsertBranchCompositionResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        upsert_branch_composition_v2(&engine, &settings, &self.runtime_mode, asset_id, req)
    }

    pub fn delete_branch_composition_v2(
        &self,
        asset_id: &str,
        comp_id: &str,
    ) -> Result<DeleteBranchCompositionResponse, ApiError> {
        let engine = self.lock_engine()?;
        delete_branch_composition_v2(&engine, asset_id, comp_id)
    }

    pub fn preview_branch_sync_v2(
        &self,
        comp_id: &str,
        req: PreviewBranchSyncRequest,
    ) -> Result<BranchSyncPreviewHttpResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        preview_branch_sync_v2(&engine, &settings, comp_id, req)
    }

    pub fn execute_branch_sync_v2(
        &self,
        comp_id: &str,
        req: ExecuteBranchSyncRequest,
    ) -> Result<BranchSyncResultHttpResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        execute_branch_sync_v2(&engine, &settings, &self.runtime_mode, comp_id, req)
    }

    pub fn propagate_branch_sync_v2(
        &self,
        asset_id: &str,
        req: PropagateBranchSyncRequest,
    ) -> Result<vault_core::PropagateSyncResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let engine = self.lock_engine()?;
        propagate_branch_sync_v2(&engine, &settings, &self.runtime_mode, asset_id, req)
    }

    // -------------------------------------------------------------------------
    // Headless-Safe NAS Sync of Branch Compositions, Assembly Slots & Dependencies
    // -------------------------------------------------------------------------

    fn build_asset_sync_ref(
        engine: &VaultEngine,
        raw_asset_id: &str,
        hint_commit_id: Option<&str>,
    ) -> Result<AssetSyncRef, ApiError> {
        let (resolved_id, opt_var_id) = engine.db().resolve_asset_ids(raw_asset_id)?;
        let asset = engine.db().get_asset_record(&resolved_id)?;
        let (character_name, skin_name, variant_name) = if let Some(vid) = opt_var_id {
            match engine.db().get_character_and_skin_for_variant(&vid) {
                Ok((ch, sk, var)) => (Some(ch.name), Some(sk.name), Some(var.name)),
                Err(_) => (asset.character_name.clone(), None, Some(asset.name.clone())),
            }
        } else {
            (asset.character_name.clone(), None, None)
        };
        Ok(AssetSyncRef {
            asset_id: resolved_id,
            asset_name: asset.name,
            asset_kind: asset.kind,
            character_name,
            skin_name,
            variant_name,
            hint_commit_id: hint_commit_id.map(ToOwned::to_owned),
        })
    }

    fn collect_compositions_bundle_inner(
        engine: &VaultEngine,
        asset_id_or_variant: &str,
        commit_id_filter: Option<&str>,
        include_last_synced_commit_slots: bool,
    ) -> Result<SyncCompositionsBundleResponse, ApiError> {
        let (resolved_asset_id, _) = engine.db().resolve_asset_ids(asset_id_or_variant)?;
        let comp_rows = engine.db().list_branch_compositions_for_asset(&resolved_asset_id)?;

        let mut compositions: Vec<SyncBranchCompositionItem> = Vec::with_capacity(comp_rows.len());
        let mut commit_ids: HashSet<String> = HashSet::new();

        if let Some(cid) = commit_id_filter.map(str::trim).filter(|s| !s.is_empty()) {
            commit_ids.insert(cid.to_string());
        }

        for (comp, slot_records) in comp_rows {
            if include_last_synced_commit_slots {
                if let Some(ref lbc) = comp.last_synced_branch_commit_id {
                    commit_ids.insert(lbc.clone());
                }
            }
            let asset_ref = Self::build_asset_sync_ref(
                engine,
                &comp.asset_id,
                comp.last_synced_branch_commit_id
                    .as_deref()
                    .or(commit_id_filter),
            )?;
            let base_ref = Self::build_asset_sync_ref(
                engine,
                &comp.base_asset_id,
                comp.last_synced_base_commit_id.as_deref(),
            )?;

            let mut slots = Vec::with_capacity(slot_records.len());
            for sr in slot_records {
                let target_asset = match sr.target_asset_id.as_deref() {
                    Some(taid) if !taid.trim().is_empty() => Self::build_asset_sync_ref(
                        engine,
                        taid,
                        sr.pinned_commit_id.as_deref(),
                    )
                    .ok(),
                    _ => None,
                };
                slots.push(SyncBranchCompositionSlotItem {
                    slot: sr.slot,
                    ordinal: sr.ordinal,
                    source_kind: sr.source_kind,
                    target_asset,
                    target_branch_name: sr.target_branch_name,
                    pinned_commit_id: sr.pinned_commit_id,
                    tracking_mode: sr.tracking_mode,
                    part_occurrence_id: sr.part_occurrence_id,
                    overlay_paths: sr.overlay_paths,
                    strip_base_materials: sr.strip_base_materials,
                    allow_texture_rewrite: sr.allow_texture_rewrite,
                    enabled: sr.enabled,
                    notes: sr.notes,
                });
            }

            compositions.push(SyncBranchCompositionItem {
                asset: asset_ref,
                branch_name: comp.branch_name,
                base_asset: base_ref,
                base_branch_name: comp.base_branch_name,
                branch_role: comp.branch_role,
                compose_mode: comp.compose_mode,
                auto_sync: comp.auto_sync,
                preserve_local_overlays: comp.preserve_local_overlays,
                recipe: comp.recipe,
                last_synced_base_commit_id: comp.last_synced_base_commit_id,
                last_synced_branch_commit_id: comp.last_synced_branch_commit_id,
                last_sync_status: comp.last_sync_status,
                last_sync_message: comp.last_sync_message,
                last_sync_report: comp.last_sync_report,
                updated_at: comp.updated_at,
                slots,
            });
        }

        let mut assembly_slots: Vec<SyncAssemblySlotItem> = Vec::new();
        let mut dependencies: Vec<SyncDependencyItem> = Vec::new();

        for cid in commit_ids {
            if let Ok(rows) = engine.db().list_assembly_slots_for_commit(&cid) {
                for r in rows {
                    if let Ok(tref) =
                        Self::build_asset_sync_ref(engine, &r.target_asset_id, Some(&r.target_commit_id))
                    {
                        assembly_slots.push(SyncAssemblySlotItem {
                            owner_commit_id: r.owner_commit_id,
                            slot: r.slot,
                            ordinal: r.ordinal,
                            target_asset: tref,
                            target_commit_id: r.target_commit_id,
                            parameters: r.parameters,
                        });
                    }
                }
            }
            if let Ok(deps) = engine.db().list_commit_dependencies(&cid) {
                for d in deps {
                    if let Ok(tref) =
                        Self::build_asset_sync_ref(engine, &d.target_asset_id, Some(&d.target_commit_id))
                    {
                        dependencies.push(SyncDependencyItem {
                            owner_commit_id: d.owner_commit_id,
                            target_asset: tref,
                            target_commit_id: d.target_commit_id,
                            role: d.role,
                            required: d.required,
                            rel_path_override: d.rel_path_override,
                            notes: d.notes,
                        });
                    }
                }
            }
        }

        let part_slots = engine
            .db()
            .get_part_slot_registry()
            .unwrap_or_else(|_| vault_core::default_part_slot_definitions());

        Ok(SyncCompositionsBundleResponse {
            asset_id: resolved_asset_id,
            compositions,
            assembly_slots,
            dependencies,
            part_slots,
        })
    }

    pub fn get_sync_compositions_bundle(
        &self,
        asset_id: &str,
        commit_id: Option<&str>,
    ) -> Result<SyncCompositionsBundleResponse, ApiError> {
        let engine = self.lock_engine()?;
        Self::collect_compositions_bundle_inner(&engine, asset_id, commit_id, true)
    }

    pub fn build_sync_compositions_push_request(
        &self,
        asset_id: &str,
        commit_id: &str,
    ) -> Result<SyncCompositionsRequest, ApiError> {
        let engine = self.lock_engine()?;
        let bundle =
            Self::collect_compositions_bundle_inner(&engine, asset_id, Some(commit_id), true)?;
        Ok(SyncCompositionsRequest {
            compositions: bundle.compositions,
            assembly_slots: bundle.assembly_slots,
            dependencies: bundle.dependencies,
            part_slots: bundle.part_slots,
            force_overwrite: false,
        })
    }

    pub fn import_synced_compositions(
        &self,
        req: SyncCompositionsRequest,
    ) -> Result<SyncCompositionsResponse, ApiError> {
        // Reject invalid/traversal hook filenames upfront before mutating SQLite
        for item in &req.compositions {
            crate::v2_assemblies::validate_recipe_hooks_only(item.recipe.as_ref())?;
        }
        let engine = self.lock_engine()?;
        let db = engine.db();
        let mut synced_compositions = 0u64;
        let mut synced_assembly_slots = 0u64;
        let mut synced_dependencies = 0u64;
        let mut skipped_items: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();

        let resolve_ref = |r: &AssetSyncRef| -> Option<String> {
            db.resolve_asset_id_by_commit_or_names(
                &r.asset_id,
                &r.asset_kind,
                &r.asset_name,
                r.character_name.as_deref(),
                r.skin_name.as_deref(),
                r.variant_name.as_deref(),
                r.hint_commit_id.as_deref(),
            )
            .ok()
            .flatten()
        };

        for item in req.compositions {
            let Some(resolved_asset_id) = resolve_ref(&item.asset) else {
                skipped_items.push(format!(
                    "composition:{}:{}: asset not found ({})",
                    item.asset.asset_name, item.branch_name, item.asset.asset_id
                ));
                continue;
            };
            let Some(resolved_base_asset_id) = resolve_ref(&item.base_asset) else {
                skipped_items.push(format!(
                    "composition:{}:{}: base asset not found ({})",
                    item.asset.asset_name, item.branch_name, item.base_asset.asset_id
                ));
                continue;
            };

            let mut slot_inputs = Vec::with_capacity(item.slots.len());
            for s in item.slots {
                let target_asset_id = match s.target_asset.as_ref() {
                    Some(tr) => {
                        let resolved = resolve_ref(tr);
                        if resolved.is_none() {
                            warnings.push(format!(
                                "composition {}:{}: slot '{}' target asset '{}' not found",
                                item.asset.asset_name, item.branch_name, s.slot, tr.asset_id
                            ));
                        }
                        resolved
                    }
                    None => None,
                };
                let pinned_commit_id = match s.pinned_commit_id.as_deref() {
                    Some(cid) if db.commit_exists(cid).unwrap_or(false) => Some(cid.to_string()),
                    Some(cid) => {
                        warnings.push(format!(
                            "composition {}:{}: slot '{}' pinned commit '{}' missing",
                            item.asset.asset_name, item.branch_name, s.slot, cid
                        ));
                        None
                    }
                    None => None,
                };
                let part_occurrence_id = match s.part_occurrence_id.as_deref() {
                    Some(oid) if db.part_occurrence_exists(oid).unwrap_or(false) => {
                        Some(oid.to_string())
                    }
                    Some(oid) => {
                        warnings.push(format!(
                            "composition {}:{}: slot '{}' part occurrence '{}' missing",
                            item.asset.asset_name, item.branch_name, s.slot, oid
                        ));
                        None
                    }
                    None => None,
                };
                slot_inputs.push(vault_core::BranchCompositionSlotInput {
                    slot: s.slot,
                    ordinal: s.ordinal,
                    source_kind: s.source_kind,
                    target_asset_id,
                    target_branch_name: s.target_branch_name,
                    pinned_commit_id,
                    tracking_mode: s.tracking_mode,
                    part_occurrence_id,
                    overlay_paths: s.overlay_paths,
                    strip_base_materials: s.strip_base_materials,
                    allow_texture_rewrite: s.allow_texture_rewrite,
                    enabled: s.enabled,
                    notes: s.notes,
                });
            }

            let sync_in = vault_core::SyncedBranchCompositionInput {
                asset_id: resolved_asset_id,
                branch_name: item.branch_name.clone(),
                base_asset_id: resolved_base_asset_id,
                base_branch_name: item.base_branch_name,
                branch_role: item.branch_role,
                compose_mode: item.compose_mode,
                auto_sync: item.auto_sync,
                preserve_local_overlays: item.preserve_local_overlays,
                recipe: item.recipe,
                last_synced_base_commit_id: item.last_synced_base_commit_id,
                last_synced_branch_commit_id: item.last_synced_branch_commit_id,
                last_sync_status: item.last_sync_status,
                last_sync_message: item.last_sync_message,
                last_sync_report: item.last_sync_report,
                updated_at: if item.updated_at.trim().is_empty() {
                    None
                } else {
                    Some(item.updated_at)
                },
                slots: slot_inputs,
                force_overwrite: req.force_overwrite,
            };

            match db.upsert_synced_branch_composition(&sync_in) {
                Ok((_, _, db_warns)) => {
                    synced_compositions += 1;
                    warnings.extend(db_warns);
                }
                Err(e) => {
                    skipped_items.push(format!(
                        "composition:{}:{}: {}",
                        item.asset.asset_name, item.branch_name, e
                    ));
                }
            }
        }

        // Group assembly_slots by owner_commit_id and replace idempotently inside BEGIN IMMEDIATE
        let mut slots_by_owner: BTreeMap<String, Vec<vault_core::AssemblySlotRecord>> =
            BTreeMap::new();
        for s in req.assembly_slots {
            if !db.commit_exists(&s.owner_commit_id).unwrap_or(false) {
                skipped_items.push(format!(
                    "assembly_slot:{}:{}: owner commit missing",
                    s.owner_commit_id, s.slot
                ));
                continue;
            }
            if !db.commit_exists(&s.target_commit_id).unwrap_or(false) {
                skipped_items.push(format!(
                    "assembly_slot:{}:{}: target commit {} missing",
                    s.owner_commit_id, s.slot, s.target_commit_id
                ));
                continue;
            }
            let Some(target_aid) = resolve_ref(&s.target_asset) else {
                skipped_items.push(format!(
                    "assembly_slot:{}:{}: target asset {} missing",
                    s.owner_commit_id, s.slot, s.target_asset.asset_id
                ));
                continue;
            };
            slots_by_owner
                .entry(s.owner_commit_id.clone())
                .or_default()
                .push(vault_core::AssemblySlotRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: s.owner_commit_id,
                    slot: s.slot,
                    ordinal: s.ordinal,
                    target_asset_id: target_aid,
                    target_commit_id: s.target_commit_id,
                    parameters: s.parameters,
                });
        }
        for (owner_cid, rows) in slots_by_owner {
            let count = rows.len() as u64;
            match db.replace_assembly_slots_for_commit(&owner_cid, &rows) {
                Ok(()) => synced_assembly_slots += count,
                Err(e) => skipped_items.push(format!("assembly_slots:{owner_cid}: {e}")),
            }
        }

        // Group dependencies by owner_commit_id and replace idempotently inside BEGIN IMMEDIATE
        let mut deps_by_owner: BTreeMap<String, Vec<vault_core::DependencyRecord>> =
            BTreeMap::new();
        for d in req.dependencies {
            if !db.commit_exists(&d.owner_commit_id).unwrap_or(false) {
                skipped_items.push(format!(
                    "dependency:{}:{}: owner commit missing",
                    d.owner_commit_id, d.role
                ));
                continue;
            }
            if !db.commit_exists(&d.target_commit_id).unwrap_or(false) {
                skipped_items.push(format!(
                    "dependency:{}:{}: target commit {} missing",
                    d.owner_commit_id, d.role, d.target_commit_id
                ));
                continue;
            }
            let Some(target_aid) = resolve_ref(&d.target_asset) else {
                skipped_items.push(format!(
                    "dependency:{}:{}: target asset {} missing",
                    d.owner_commit_id, d.role, d.target_asset.asset_id
                ));
                continue;
            };
            deps_by_owner
                .entry(d.owner_commit_id.clone())
                .or_default()
                .push(vault_core::DependencyRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: d.owner_commit_id,
                    target_asset_id: target_aid,
                    target_commit_id: d.target_commit_id,
                    role: d.role,
                    required: d.required,
                    rel_path_override: d.rel_path_override,
                    notes: d.notes,
                });
        }
        for (owner_cid, rows) in deps_by_owner {
            let count = rows.len() as u64;
            match db.replace_commit_dependencies_for_commit(&owner_cid, &rows) {
                Ok(()) => synced_dependencies += count,
                Err(e) => skipped_items.push(format!("dependencies:{owner_cid}: {e}")),
            }
        }

        let mut synced_part_slots = 0u64;
        if !req.part_slots.is_empty() {
            let mut merged = db
                .get_part_slot_registry()
                .unwrap_or_else(|_| vault_core::default_part_slot_definitions());
            let mut changed = false;

            let normalize_keywords =
                |slot_key: &str, kws: &[String], warnings: &mut Vec<String>| -> Vec<String> {
                    let mut seen = HashSet::new();
                    let mut out = Vec::new();
                    let mut dropped = 0usize;
                    for raw in kws {
                        let kw = raw.trim().to_lowercase();
                        if !kw.is_empty() && seen.insert(kw.clone()) {
                            if out.len() < vault_core::MAX_PART_SLOT_KEYWORDS {
                                out.push(kw);
                            } else {
                                dropped += 1;
                            }
                        }
                    }
                    if dropped > 0 {
                        warnings.push(format!(
                            "part_slot_registry slot '{slot_key}': capped keywords at {} (dropped {dropped} overflow keyword(s))",
                            vault_core::MAX_PART_SLOT_KEYWORDS
                        ));
                    }
                    out
                };

            let union_keywords = |slot_key: &str,
                                  existing: &[String],
                                  incoming: &[String],
                                  warnings: &mut Vec<String>|
             -> Vec<String> {
                let mut out = normalize_keywords(slot_key, existing, warnings);
                let mut seen: HashSet<String> = out.iter().cloned().collect();
                let mut dropped = 0usize;
                for raw in incoming {
                    let kw = raw.trim().to_lowercase();
                    if !kw.is_empty() && seen.insert(kw.clone()) {
                        if out.len() < vault_core::MAX_PART_SLOT_KEYWORDS {
                            out.push(kw);
                        } else {
                            dropped += 1;
                        }
                    }
                }
                if dropped > 0 {
                    warnings.push(format!(
                        "part_slot_registry slot '{slot_key}': capped keywords at {} (dropped {dropped} overflow keyword(s))",
                        vault_core::MAX_PART_SLOT_KEYWORDS
                    ));
                }
                out
            };

            for incoming in &req.part_slots {
                let key = incoming.key.trim().to_ascii_lowercase();
                if key.is_empty() {
                    continue;
                }
                if let Some(existing) = merged.iter_mut().find(|s| s.key == key) {
                    if existing.builtin {
                        let new_kws = if req.force_overwrite {
                            normalize_keywords(&key, &incoming.keywords, &mut warnings)
                        } else {
                            union_keywords(&key, &existing.keywords, &incoming.keywords, &mut warnings)
                        };
                        if new_kws != existing.keywords {
                            existing.keywords = new_kws;
                            changed = true;
                            synced_part_slots += 1;
                        }
                    } else if !incoming.builtin {
                        let mut slot_changed = false;
                        let new_label = incoming.label.trim();
                        if !new_label.is_empty() && new_label != existing.label {
                            existing.label = new_label.to_string();
                            slot_changed = true;
                        }
                        if incoming.role != existing.role {
                            existing.role = incoming.role;
                            slot_changed = true;
                        }
                        if incoming.default_draw_order != existing.default_draw_order {
                            existing.default_draw_order = incoming.default_draw_order;
                            slot_changed = true;
                        }
                        let new_kws = if req.force_overwrite {
                            normalize_keywords(&key, &incoming.keywords, &mut warnings)
                        } else {
                            union_keywords(&key, &existing.keywords, &incoming.keywords, &mut warnings)
                        };
                        if new_kws != existing.keywords {
                            existing.keywords = new_kws;
                            slot_changed = true;
                        }
                        if slot_changed {
                            changed = true;
                            synced_part_slots += 1;
                        }
                    }
                } else if !incoming.builtin {
                    let kws = normalize_keywords(&key, &incoming.keywords, &mut warnings);
                    merged.push(vault_core::PartSlotDefinition {
                        key,
                        label: incoming.label.trim().to_string(),
                        role: incoming.role,
                        keywords: kws,
                        default_draw_order: incoming.default_draw_order,
                        builtin: false,
                    });
                    changed = true;
                    synced_part_slots += 1;
                }
            }

            if changed {
                match vault_core::validate_part_slot_definitions(&merged) {
                    Ok(validated) => {
                        if let Err(e) = db.save_part_slot_registry(&validated) {
                            warnings.push(format!("part_slot_registry save failed: {e}"));
                            synced_part_slots = 0;
                        }
                    }
                    Err(e) => {
                        warnings.push(format!("part_slot_registry merge rejected: {e}"));
                        synced_part_slots = 0;
                    }
                }
            }
        }

        Ok(SyncCompositionsResponse {
            synced_compositions,
            synced_assembly_slots,
            synced_dependencies,
            synced_part_slots,
            skipped_items,
            warnings,
        })
    }

    pub fn mark_shadow_synced_v2(
        &self,
        comp_id: &str,
        req: MarkShadowSyncedRequest,
    ) -> Result<vault_core::BranchCompositionSummary, ApiError> {
        let engine = self.lock_engine()?;
        mark_shadow_synced_v2(&engine, comp_id, req)
    }

    /// Creates a running `nas_push` job row (`progress: 0.0`, `stage: "prepare"`) for async push tracking.
    pub fn create_nas_push_job(&self, version_id: &str) -> Result<vault_core::JobRecord, ApiError> {
        let engine = self.lock_engine()?;
        let now = chrono::Utc::now();
        let now_str = now.to_rfc3339();
        let job = vault_core::JobRecord {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "nas_push".to_string(),
            input_hash: version_id.to_string(),
            status: "running".to_string(),
            progress: 0.0,
            stage: "prepare".to_string(),
            message: "正在检查 NAS 能力与去重缺块...".to_string(),
            error_code: None,
            error_detail: None,
            result: Some(serde_json::json!({
                "phase": "prepare",
                "uploadedItems": 0,
                "totalItems": 0,
                "skippedItems": 0,
                "uploadedBytes": 0,
                "totalUploadBytes": 0,
                "savedBytes": 0,
                "speedBytesPerSec": 0,
                "currentItem": "",
            })),
            artifact_path: None,
            created_at: now_str.clone(),
            updated_at: now_str,
        };
        engine.db().insert_job(&job)?;
        Ok(job)
    }

    pub fn update_nas_push_job_progress(
        &self,
        job_id: &str,
        progress: f64,
        stage: &str,
        message: &str,
        result: Option<serde_json::Value>,
    ) -> Result<(), ApiError> {
        let engine = self.lock_engine()?;
        let mut job = engine.db().get_job(job_id)?;
        if job.status == "cancelled" || job.status == "succeeded" || job.status == "failed" {
            return Ok(());
        }
        job.progress = progress.clamp(0.0, 1.0);
        job.stage = stage.to_string();
        job.message = message.to_string();
        if let Some(val) = result {
            job.result = Some(val);
        }
        job.updated_at = chrono::Utc::now().to_rfc3339();
        engine.db().update_job(&job)?;
        Ok(())
    }

    pub fn complete_nas_push_job(
        &self,
        job_id: &str,
        message: &str,
        result: serde_json::Value,
    ) -> Result<(), ApiError> {
        self.job_cancel.clear(job_id);
        let engine = self.lock_engine()?;
        let mut job = engine.db().get_job(job_id)?;
        job.status = "succeeded".to_string();
        job.progress = 1.0;
        job.stage = "done".to_string();
        job.message = message.to_string();
        job.result = Some(result);
        job.updated_at = chrono::Utc::now().to_rfc3339();
        engine.db().update_job(&job)?;
        let _ = engine.db().delete_leases_for_job(&job.id);
        Ok(())
    }

    pub fn fail_nas_push_job(
        &self,
        job_id: &str,
        error_code: &str,
        error_detail: &str,
    ) -> Result<(), ApiError> {
        self.job_cancel.clear(job_id);
        let engine = self.lock_engine()?;
        let job = engine.db().get_job(job_id)?;
        if job.status == "cancelled" {
            return Ok(());
        }
        let _ = crate::v2_jobs::fail_job(&engine, job, error_code, error_detail)?;
        Ok(())
    }

    pub fn mark_nas_push_job_cancelled(
        &self,
        job_id: &str,
        message: &str,
        result: Option<serde_json::Value>,
    ) -> Result<(), ApiError> {
        self.job_cancel.clear(job_id);
        let engine = self.lock_engine()?;
        let mut job = engine.db().get_job(job_id)?;
        job.status = "cancelled".to_string();
        job.stage = "cancelled".to_string();
        job.message = message.to_string();
        if let Some(val) = result {
            job.result = Some(val);
        }
        job.updated_at = chrono::Utc::now().to_rfc3339();
        engine.db().update_job(&job)?;
        let _ = engine.db().delete_leases_for_job(&job.id);
        Ok(())
    }

    pub fn is_job_cancelled(&self, job_id: &str) -> bool {
        self.job_cancel.is_cancelled(job_id)
    }

    // -------------------------------------------------------------------------
    // Custom Library Groups / Categories & Asset Kinds (#108)
    // -------------------------------------------------------------------------

    pub fn list_categories_v2(&self) -> Result<vault_core::CategoriesListResponse, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.db().list_categories_with_memberships()?)
    }

    pub fn create_category_v2(
        &self,
        input: vault_core::CreateCategoryInput,
    ) -> Result<vault_core::CategoryRecord, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.db().create_category(input)?)
    }

    pub fn update_category_v2(
        &self,
        category_id: &str,
        input: vault_core::UpdateCategoryInput,
    ) -> Result<vault_core::CategoryRecord, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.db().update_category(category_id, input)?)
    }

    pub fn delete_category_v2(
        &self,
        category_id: &str,
    ) -> Result<DeleteCategoryHttpResponse, ApiError> {
        let engine = self.lock_engine()?;
        engine.db().delete_category(category_id)?;
        Ok(DeleteCategoryHttpResponse {
            deleted: true,
            category_id: category_id.to_string(),
        })
    }

    pub fn set_asset_categories_v2(
        &self,
        asset_id: &str,
        input: vault_core::SetAssetCategoriesInput,
    ) -> Result<SetAssetCategoriesHttpResponse, ApiError> {
        let engine = self.lock_engine()?;
        let asset = engine.db().set_asset_categories(
            asset_id,
            &input.category_ids,
            input.asset_kind.as_deref(),
        )?;
        Ok(SetAssetCategoriesHttpResponse {
            asset_id: asset.id.clone(),
            category_ids: asset.category_ids.clone(),
            asset_kind: asset.kind.clone(),
            asset,
        })
    }

    pub fn batch_assign_category_v2(
        &self,
        input: vault_core::BatchAssignCategoryInput,
    ) -> Result<vault_core::BatchAssignCategoryResponse, ApiError> {
        let engine = self.lock_engine()?;
        let updated_count = engine.db().batch_assign_category(
            &input.asset_ids,
            &input.category_id,
            &input.mode,
        )?;
        Ok(vault_core::BatchAssignCategoryResponse { updated_count })
    }

    // -------------------------------------------------------------------------
    // Reference Image / Concept & 3-View Library (#202)
    // -------------------------------------------------------------------------

    pub fn list_references_v2(
        &self,
        query: ListReferencesQuery,
    ) -> Result<ReferenceListResponse, ApiError> {
        // Phase 1: Pure SQLite snapshot + CAS handles + batched blob_image_meta under brief lock
        let (raw_sets, known_chars, type_labels, meta_cache) = {
            let engine = self.lock_engine()?;
            snapshot_all_references(&engine)?
        };
        // Phase 2: Lock-free cached lookup / 64 KiB header dimension probing & filtering
        let (resp, newly_probed) = filter_and_build_reference_list(
            raw_sets,
            known_chars,
            type_labels,
            &meta_cache,
            &query,
        );
        self.persist_blob_image_meta(&newly_probed);
        Ok(resp)
    }

    pub fn get_reference_type_labels_v2(&self) -> Result<ReferenceTypeLabelsResponse, ApiError> {
        let engine = self.lock_engine()?;
        let labels = engine.db().get_reference_type_labels()?;
        Ok(ReferenceTypeLabelsResponse {
            labels,
            defaults: vault_core::VaultDb::default_reference_type_labels(),
        })
    }

    pub fn update_reference_type_labels_v2(
        &self,
        req: UpdateReferenceTypeLabelsRequest,
    ) -> Result<ReferenceTypeLabelsResponse, ApiError> {
        let engine = self.lock_engine()?;
        let labels = engine.db().set_reference_type_labels(&req.labels)?;
        Ok(ReferenceTypeLabelsResponse {
            labels,
            defaults: vault_core::VaultDb::default_reference_type_labels(),
        })
    }

    pub fn create_reference_v2(
        &self,
        req: CreateReferenceRequest,
    ) -> Result<ReferenceSetDto, ApiError> {
        if req.title.trim().is_empty() {
            return Err(ApiError::bad_request("Reference title cannot be empty"));
        }
        // Phase 1: Stage any local sourceDir / sourceFiles images into CAS 100% LOCK-FREE!
        let _io_read = self.acquire_storage_read()?;
        let cas = self.cas_snapshot()?;
        let staged = stage_reference_source_images(
            &cas,
            req.source_dir.as_deref(),
            &req.source_files,
        )?;

        // Phase 2: Commit asset, reference_meta, categories & initial version under brief lock
        let raw = {
            let engine = self.lock_engine()?;
            commit_new_reference_set(&engine, &req, staged)?
        };
        // Phase 3: Hydrate image dims lock-free (using cached blob_image_meta)
        let (dto, newly_probed) = hydrate_reference_dto(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upload_reference_image_v2(
        &self,
        asset_id: &str,
        bytes: &[u8],
        file_name: Option<&str>,
        content_type: Option<&str>,
        message: Option<&str>,
        version_label: Option<&str>,
        replace_existing: bool,
    ) -> Result<ReferenceSetDto, ApiError> {
        if bytes.is_empty() {
            return Err(ApiError::bad_request("Reference image payload cannot be empty"));
        }
        let ext = detect_reference_image_ext(bytes, content_type, file_name).ok_or_else(|| {
            ApiError::bad_request(
                "Unsupported reference image format; expected PNG, JPEG, WebP, or BMP bytes",
            )
        })?;

        // Phase 1: BLAKE3 hash + atomic CAS write 100% LOCK-FREE!
        let _io_read = self.acquire_storage_read()?;
        let cas = self.cas_snapshot()?;
        let pre_hash = CasStore::hash_bytes(bytes);
        let clean_name = sanitize_upload_image_name(file_name, ext, &pre_hash[..8]);
        let stored = cas.put_bytes(bytes, Some(&clean_name))?;

        // Phase 2: Brief SQLite lock to commit reference snapshot & update dual cover slots
        let raw = {
            let engine = self.lock_engine()?;
            commit_uploaded_reference_image(
                &engine,
                asset_id,
                &stored,
                &clean_name,
                message,
                version_label,
                replace_existing,
            )?
        };
        let (dto, newly_probed) = hydrate_reference_dto(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    pub fn update_reference_v2(
        &self,
        asset_id: &str,
        req: UpdateReferenceRequest,
    ) -> Result<ReferenceSetDto, ApiError> {
        let raw = {
            let engine = self.lock_engine()?;
            let existing = engine.db().get_asset_record(asset_id)?;
            if existing.kind != "reference" {
                return Err(ApiError::bad_request(format!(
                    "Asset {} is kind '{}', expected 'reference'",
                    existing.id, existing.kind
                )));
            }
            let clean_tags: Option<Vec<String>> = req.tags.map(|list| {
                list.into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            });
            engine.db().update_reference_asset(
                &existing.id,
                req.title.as_deref(),
                req.character_name.as_deref(),
                req.skin_name.as_deref(),
                req.ref_type.as_deref(),
                clean_tags.as_deref(),
                req.notes.as_deref(),
            )?;
            if let Some(ref cats) = req.category_ids {
                engine
                    .db()
                    .set_asset_categories(&existing.id, cats, Some("reference"))?;
            }
            snapshot_single_reference(&engine, &existing.id)?
        };
        let (dto, newly_probed) = hydrate_reference_dto(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    pub fn delete_reference_v2(&self, asset_id: &str) -> Result<DeleteVariantResponse, ApiError> {
        let _io_write = self.acquire_storage_write()?;
        let pinned = self.active_pinned_hashes();
        let (variant_id, reclaim) = {
            let engine = self.lock_engine()?;
            let db = engine.db();
            let asset = db.get_asset_record(asset_id)?;
            if asset.kind != "reference" {
                return Err(ApiError::bad_request(format!(
                    "Asset {} is kind '{}', expected 'reference'",
                    asset.id, asset.kind
                )));
            }
            let variant_id = asset.legacy_variant_id.ok_or_else(|| {
                ApiError::internal(format!("Reference asset {} has no backing variant", asset.id))
            })?;
            let released = db.list_variant_file_hashes(&variant_id)?;
            db.delete_variant(&variant_id, true)?;
            let reclaim = engine.sweep_unreferenced_storage_with_options(
                &pinned,
                Some(&released),
                vault_core::ORPHAN_DISK_GRACE,
            )?;
            let mut unpin_ids = vec![variant_id.clone()];
            if !asset.id.is_empty() && asset.id != variant_id {
                unpin_ids.push(asset.id);
            }
            unpin_mirror_asset_ids(&engine, &unpin_ids);
            (variant_id, reclaim)
        };
        self.remove_cached_variant_thumbnails(&variant_id);
        Ok(DeleteVariantResponse {
            deleted: true,
            variant_id,
            reclaimed_bytes: reclaim.reclaimed_bytes,
            removed_blobs: reclaim.removed_blobs,
            removed_chunks: reclaim.removed_chunks,
        })
    }

    pub fn delete_reference_image_v2(
        &self,
        asset_id: &str,
        file_id: &str,
    ) -> Result<ReferenceSetDto, ApiError> {
        let raw = {
            let engine = self.lock_engine()?;
            commit_delete_reference_image(&engine, asset_id, file_id)?
        };
        let (dto, newly_probed) = hydrate_reference_dto(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    pub fn list_reference_versions_v2(
        &self,
        asset_id: &str,
    ) -> Result<ReferenceVersionListResponse, ApiError> {
        let engine = self.lock_engine()?;
        list_reference_versions(&engine, asset_id)
    }

    pub fn get_reference_version_v2(
        &self,
        asset_id: &str,
        version_id: &str,
    ) -> Result<ReferenceVersionDetailDto, ApiError> {
        let raw = {
            let engine = self.lock_engine()?;
            snapshot_reference_version_detail(&engine, asset_id, version_id)?
        };
        let (dto, newly_probed) = hydrate_reference_version_detail(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    pub fn create_reference_version_v2(
        &self,
        asset_id: &str,
        req: CreateReferenceVersionRequest,
    ) -> Result<ReferenceSetDto, ApiError> {
        let raw = {
            let engine = self.lock_engine()?;
            commit_create_reference_version(&engine, asset_id, &req)?
        };
        let (dto, newly_probed) = hydrate_reference_dto(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    pub fn update_reference_version_v2(
        &self,
        asset_id: &str,
        version_id: &str,
        req: UpdateReferenceVersionRequest,
    ) -> Result<ReferenceVersionDetailDto, ApiError> {
        let raw = {
            let engine = self.lock_engine()?;
            commit_update_reference_version(&engine, asset_id, version_id, &req)?
        };
        let (dto, newly_probed) = hydrate_reference_version_detail(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    pub fn restore_reference_version_v2(
        &self,
        asset_id: &str,
        version_id: &str,
        req: RestoreReferenceVersionRequest,
    ) -> Result<ReferenceSetDto, ApiError> {
        let raw = {
            let engine = self.lock_engine()?;
            commit_restore_reference_version(&engine, asset_id, version_id, &req)?
        };
        let (dto, newly_probed) = hydrate_reference_dto(raw);
        self.persist_blob_image_meta(&newly_probed);
        Ok(dto)
    }

    pub fn apply_startup_mirror_overrides(
        &self,
        node_name: Option<String>,
        remote_url: Option<String>,
        remote_token: Option<String>,
        sync_interval_mins: Option<u32>,
    ) -> Result<(), ApiError> {
        if node_name.is_none()
            && remote_url.is_none()
            && remote_token.is_none()
            && sync_interval_mins.is_none()
        {
            return Ok(());
        }
        let engine = self.lock_engine()?;
        let mut cfg = engine.get_edge_mirror_config()?;
        let mut changed = false;
        if let Some(nn) = node_name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            cfg.node_name = nn;
            changed = true;
        }
        if let Some(url) = remote_url.map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty()) {
            cfg.remote_url = url;
            cfg.enabled = true;
            if cfg.mode == vault_core::EdgeMirrorMode::Standalone {
                cfg.mode = vault_core::EdgeMirrorMode::EdgeMirror;
            }
            changed = true;
        }
        if let Some(tok) = remote_token.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            cfg.remote_token = tok;
            changed = true;
        }
        if let Some(mins) = sync_interval_mins {
            cfg.sync_interval_mins = mins;
            if mins > 0 {
                cfg.enabled = true;
            }
            changed = true;
        }
        if changed {
            engine.save_edge_mirror_config(&cfg)?;
        }
        Ok(())
    }

    pub(crate) fn lock_engine(&self) -> Result<std::sync::MutexGuard<'_, VaultEngine>, ApiError> {
        self.engine
            .lock()
            .map_err(|_| ApiError::internal("VaultEngine mutex poisoned"))
    }

    pub(crate) fn lock_settings(&self) -> Result<std::sync::MutexGuard<'_, AppSettings>, ApiError> {
        self.settings
            .lock()
            .map_err(|_| ApiError::internal("Settings mutex poisoned"))
    }
}

fn detect_thumbnail_extension(bytes: &[u8], content_type: Option<&str>) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("jpg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if let Some(ct) = content_type {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("image/png") {
            return Some("png");
        }
        if lower.contains("image/jpeg") || lower.contains("image/jpg") {
            return Some("jpg");
        }
        if lower.contains("image/webp") {
            return Some("webp");
        }
    }
    None
}

fn non_empty_path(s: &str) -> Option<PathBuf> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn parse_external_app(raw: &str) -> Result<ExternalApp, ApiError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "blender" => Ok(ExternalApp::Blender),
        "pmxeditor" | "pmx_editor" | "pmx-editor" | "pe" => Ok(ExternalApp::PmxEditor),
        "md" | "marvelousdesigner" | "marvelous_designer" | "marvelous-designer" => {
            Ok(ExternalApp::MarvelousDesigner)
        }
        "explorer" | "folder" | "dir" => Ok(ExternalApp::Explorer),
        other => Err(ApiError::bad_request(format!(
            "Unsupported external app '{other}'. Expected blender|pmxeditor|md|explorer"
        ))),
    }
}

fn map_scan_role(role: ScanFileRole) -> FileRole {
    match role {
        ScanFileRole::Blend => FileRole::Blend,
        ScanFileRole::Pmx => FileRole::Pmx,
        ScanFileRole::Texture => FileRole::Texture,
        ScanFileRole::Md => FileRole::Md,
        ScanFileRole::Vmd => FileRole::Vmd,
        ScanFileRole::Thumbnail => FileRole::Thumbnail,
        ScanFileRole::Other => FileRole::Other,
    }
}

fn map_pmx_stats(stats: &scanner_pmx::pmx::PmxQuickStats) -> PmxQuickStats {
    PmxQuickStats {
        vertex_count: stats.vertex_count as u64,
        material_count: stats.material_count as u64,
        bone_count: stats.bone_count as u64,
        morph_count: stats.morph_count as u64,
        rigid_body_count: stats.rigid_body_count as u64,
        joint_count: stats.joint_count as u64,
        texture_count: stats.texture_count as u64,
    }
}

/// Normalizes a directory path to a canonical lowercase `/` key for child-variant containment checks.
pub(crate) fn normalize_dir_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy();
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.to_string()
    };
    let forward = stripped.replace('\\', "/");
    let trimmed = forward.trim_end_matches('/');
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn collect_other_variant_dir_keys(
    db: &vault_core::VaultDb,
    exclude_variant_id: &str,
) -> Result<HashSet<String>, ApiError> {
    let mut keys = HashSet::new();
    for v in db.list_variants()? {
        if v.id != exclude_variant_id && !v.work_dir.trim().is_empty() {
            keys.insert(normalize_dir_key(Path::new(&v.work_dir)));
        }
    }
    Ok(keys)
}

/// Matches `scanner-pmx` ignored scratch/archive/test/reference subdirectories (including wildcards).
fn is_ignored_variant_subdir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git"
            | ".svn"
            | "__pycache__"
            | "node_modules"
            | ".agents"
            | ".vscode"
            | "制作记录"
            | "08_制作记录"
            | "19_pmx制作"
            | "21_pmx制作"
            | "20_整套复查"
            | "换底工具"
            | "三视图分幅"
            | "03_pmx压缩包"
            | "03_pmx分包"
            | "07_工作版归档"
            | "07_压缩包"
            | "07_pmx分包"
            | "08_插件实测"
    ) || lower.ends_with("_history")
        || lower.ends_with("参考")
        || lower.ends_with("压缩包")
        || lower.ends_with("分包")
        || lower.ends_with("归档")
        || lower.ends_with("_实测")
        || lower.ends_with("_复测")
        || lower.starts_with(".savepoints")
        || lower.starts_with("09_mmd与插件")
        || lower.starts_with("10_pe与bmt")
        || lower.starts_with("11_pe与bmt")
}

fn is_ignored_variant_filename(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.starts_with(".restore-tmp-")
        || lower.starts_with(".tmp-")
        || lower.ends_with(".blend1")
        || lower.ends_with(".blend2")
        || lower.ends_with(".npz")
        || lower.ends_with(".npy")
        || lower.ends_with(".zip")
        || lower.ends_with(".7z")
        || lower.ends_with(".rar")
}

/// Collects trackable files in a variant's `work_dir` for snapshotting, skipping:
/// - scratch/archive/cache subdirs (`is_ignored_variant_subdir`)
/// - any nested subdirectories that belong to other registered child variants (`child_variant_dirs`)
fn collect_variant_snapshot_files(
    work_dir: &Path,
    child_variant_dirs: &HashSet<String>,
) -> Result<Vec<SnapshotFileInput>, ApiError> {
    let mut results = Vec::new();
    for entry in WalkDir::new(work_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.path() == work_dir {
                return true;
            }
            if e.file_type().is_dir() {
                if let Some(name) = e.file_name().to_str() {
                    if is_ignored_variant_subdir(name) {
                        return false;
                    }
                }
                if !child_variant_dirs.is_empty()
                    && child_variant_dirs.contains(&normalize_dir_key(e.path()))
                {
                    return false;
                }
            }
            true
        })
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if is_ignored_variant_filename(file_name) {
            continue;
        }
        let rel = match path.strip_prefix(work_dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let rel_str = normalize_rel_path(&rel.to_string_lossy())?;
        let role = classify_variant_file_role(path, &rel_str);
        results.push(SnapshotFileInput {
            rel_path: rel_str,
            abs_source_path: path.to_string_lossy().to_string(),
            role,
        });
    }
    results.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(results)
}

fn collect_working_file_dtos(
    work_dir: &Path,
    child_variant_dirs: &HashSet<String>,
) -> Vec<FileEntryDto> {
    if !work_dir.is_dir() {
        return Vec::new();
    }
    let Ok(items) = collect_variant_snapshot_files(work_dir, child_variant_dirs) else {
        return Vec::new();
    };
    items
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let meta = fs::metadata(&item.abs_source_path).ok();
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| chrono::DateTime::from_timestamp(d.as_secs() as i64, 0))
                .map(|dt| dt.to_rfc3339());
            FileEntryDto {
                id: format!("work-{idx}-{}", item.rel_path),
                version_id: None,
                rel_path: item.rel_path,
                abs_source_path: Some(item.abs_source_path),
                role: item.role,
                blake3_hash: None,
                raw_size: size,
                stored_size: 0,
                mtime,
            }
        })
        .collect()
}

fn classify_variant_file_role(path: &Path, rel_path: &str) -> FileRole {
    let lower_rel = rel_path.to_ascii_lowercase();
    let is_in_tex_dir = lower_rel.starts_with("tex/")
        || lower_rel.contains("/tex/")
        || lower_rel.starts_with("tex_local/")
        || lower_rel.contains("/tex_local/")
        || lower_rel.starts_with("cel/")
        || lower_rel.contains("/cel/")
        || lower_rel.starts_with("pbr/");
    let is_in_preview_dir = lower_rel.starts_with("preview/")
        || lower_rel.contains("/preview/")
        || lower_rel.starts_with("预览/")
        || lower_rel.contains("/预览/")
        || lower_rel.starts_with("验证/")
        || lower_rel.contains("/验证/");

    let base = FileRole::classify_path(path);
    if is_in_tex_dir && base == FileRole::Thumbnail {
        return FileRole::Texture;
    }
    if is_in_preview_dir && base == FileRole::Texture {
        return FileRole::Thumbnail;
    }
    base
}

fn select_primary_pmx_from_inputs(files: &[SnapshotFileInput]) -> Option<&SnapshotFileInput> {
    let mut pmx_files: Vec<&SnapshotFileInput> =
        files.iter().filter(|f| f.role == FileRole::Pmx).collect();
    if pmx_files.is_empty() {
        return None;
    }
    pmx_files.sort_by_key(|f| {
        let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
        let size = fs::metadata(&f.abs_source_path).map(|m| m.len()).unwrap_or(0);
        (if is_lite { 0 } else { 1 }, size)
    });
    pmx_files.last().copied()
}

fn select_pmx_diff_pair<'a>(
    from_files: &'a [VersionFile],
    to_files: &'a [VersionFile],
) -> Option<(&'a VersionFile, &'a VersionFile)> {
    let from_pmx_list: Vec<&VersionFile> = from_files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .collect();
    let to_pmx_list: Vec<&VersionFile> = to_files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .collect();

    if from_pmx_list.is_empty() || to_pmx_list.is_empty() {
        return None;
    }

    // Prefer matching same rel_path (preferring non-Lite, largest)
    let mut common_pairs: Vec<(&VersionFile, &VersionFile)> = Vec::new();
    for f in &from_pmx_list {
        if let Some(t) = to_pmx_list
            .iter()
            .find(|t| t.rel_path.eq_ignore_ascii_case(&f.rel_path))
        {
            common_pairs.push((f, *t));
        }
    }

    if !common_pairs.is_empty() {
        common_pairs.sort_by_key(|(f, _)| {
            let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
            (if is_lite { 0 } else { 1 }, f.raw_size)
        });
        common_pairs.last().copied()
    } else {
        let best_from = *from_pmx_list.iter().max_by_key(|f| f.raw_size)?;
        let best_to = *to_pmx_list.iter().max_by_key(|f| f.raw_size)?;
        Some((best_from, best_to))
    }
}

fn compute_pmx_diff_from_handles(
    from_rel: &str,
    from_handle: &ArchivedFileHandle,
    to_rel: &str,
    to_handle: &ArchivedFileHandle,
    from_files: &[VersionFile],
    to_files: &[VersionFile],
) -> Option<PmxDiffReport> {
    let from_bytes = from_handle.read_all().ok()?;
    let to_bytes = to_handle.read_all().ok()?;

    let from_doc = parse_pmx_bytes(&from_bytes).ok()?;
    let to_doc = parse_pmx_bytes(&to_bytes).ok()?;

    let from_tex_hashes = build_pmx_texture_hash_map(from_rel, from_files);
    let to_tex_hashes = build_pmx_texture_hash_map(to_rel, to_files);

    Some(diff_pmx_with_texture_hashes(
        &from_doc,
        &to_doc,
        from_rel,
        to_rel,
        Some(&from_tex_hashes),
        Some(&to_tex_hashes),
    ))
}

fn build_pmx_texture_hash_map(
    pmx_rel_path: &str,
    files: &[VersionFile],
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let pmx_parent = Path::new(pmx_rel_path)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();

    for f in files {
        let norm = normalize_pmx_rel_path(&f.rel_path);
        map.insert(norm.clone(), f.blake3_hash.clone());
        if !pmx_parent.is_empty() {
            let prefix = format!("{}/", pmx_parent.trim_end_matches('/'));
            if let Some(stripped) = norm.strip_prefix(&prefix) {
                map.insert(stripped.to_string(), f.blake3_hash.clone());
            } else if norm
                .to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
            {
                let stripped = &norm[prefix.len()..];
                map.insert(stripped.to_string(), f.blake3_hash.clone());
            }
        }
    }
    map
}

pub(crate) fn unpin_mirror_asset_ids(engine: &VaultEngine, ids: &[String]) {
    let mut targets: HashSet<String> = HashSet::new();
    for raw in ids {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        targets.insert(trimmed.to_string());
        if let Ok((aid, vid_opt)) = engine.db().resolve_asset_ids(trimmed) {
            if !aid.trim().is_empty() {
                targets.insert(aid.trim().to_string());
            }
            if let Some(vid) = vid_opt {
                if !vid.trim().is_empty() {
                    targets.insert(vid.trim().to_string());
                }
            }
        }
    }
    if targets.is_empty() {
        return;
    }
    if let Ok(mut cfg) = engine.get_edge_mirror_config() {
        let before_assets = cfg.pinned_asset_ids.len();
        cfg.pinned_asset_ids
            .retain(|id| !targets.contains(id.trim()));
        let before_branches = cfg.pinned_branches.len();
        cfg.pinned_branches.retain(|spec| {
            spec.split_once(':')
                .map(|(aid, _)| !targets.contains(aid.trim()))
                .unwrap_or(true)
        });
        if cfg.pinned_asset_ids.len() != before_assets
            || cfg.pinned_branches.len() != before_branches
        {
            let _ = engine.save_edge_mirror_config(&cfg);
        }
    }
    if let Ok(Some(raw)) = engine
        .db()
        .get_setting(vault_core::VaultDb::EDGE_MIRROR_PREFS_SETTING_KEY)
    {
        if let Ok(mut prefs_val) = serde_json::from_str::<serde_json::Value>(&raw) {
            let mut changed = false;
            if let Some(arr) = prefs_val
                .get_mut("pinnedTargets")
                .and_then(|v| v.as_array_mut())
            {
                let before = arr.len();
                arr.retain(|target| {
                    let Some(obj) = target.as_object() else {
                        return true;
                    };
                    let kind = obj
                        .get("kind")
                        .or_else(|| obj.get("type"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_ascii_lowercase())
                        .unwrap_or_default();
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
                        if targets.contains(aid) {
                            return false;
                        }
                    }
                    let branch_spec_opt = obj
                        .get("branchName")
                        .or_else(|| obj.get("branch"))
                        .or_else(|| {
                            if kind == "branch" {
                                obj.get("value").or_else(|| obj.get("target"))
                            } else {
                                None
                            }
                        })
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| s.contains(':'));
                    if let Some(spec) = branch_spec_opt {
                        if let Some((aid, _)) = spec.split_once(':') {
                            if targets.contains(aid.trim()) {
                                return false;
                            }
                        }
                    }
                    true
                });
                changed = arr.len() != before;
            }
            if changed {
                if let Ok(json) = serde_json::to_string(&prefs_val) {
                    let _ = engine
                        .db()
                        .set_setting(vault_core::VaultDb::EDGE_MIRROR_PREFS_SETTING_KEY, &json);
                }
            }
        }
    }
}

/// Returns `true` only when `cas.verify_blob` failed due to payload corruption (hash mismatch or
/// pure Zstd/data decode error), excluding transient/OS errors such as `PermissionDenied`,
/// `NotFound`, `WouldBlock`, `Interrupted`, or any `std::io::Error` carrying a `raw_os_error()`.
pub(crate) fn is_corruption_verify_error(err: &vault_core::VaultError) -> bool {
    match err {
        vault_core::VaultError::IntegrityMismatch { .. } => true,
        vault_core::VaultError::Io(io_err) => {
            if matches!(
                io_err.kind(),
                std::io::ErrorKind::PermissionDenied
                    | std::io::ErrorKind::NotFound
                    | std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::Interrupted
            ) {
                return false;
            }
            matches!(
                io_err.kind(),
                std::io::ErrorKind::InvalidData
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::Other
            ) && io_err.raw_os_error().is_none()
        }
        _ => false,
    }
}
