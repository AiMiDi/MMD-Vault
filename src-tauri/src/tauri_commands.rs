use crate::api_types::{
    CapabilitiesV2Response, CompareVersionsRequest, CreateCommitV2HttpRequest, CreateRefV2Request,
    CreateVersionHttpRequest, DeleteRefV2Response, DeleteVariantResponse, ExportReleaseHttpRequest,
    ExportReleaseResponse, GenerateThumbnailsRequest, GenerateThumbnailsResponse,
    ImportSavePointsResponse, LaunchExternalRequest, LaunchExternalResponse, MergePreviewV2Request,
    RestoreVersionHttpRequest, ScanSummaryResponse, ScanWorkspaceRequest, SyncPullRequest,
    SyncPullResponse, SyncPushRequest, SyncPushResponse, SyncTestRequest, SyncTestResponse,
    TextureItemDto, UpdateVariantHttpRequest, VaultVerifyResponse,
};
use crate::service::{AppState, VariantDetailResponse, VersionCompareResponse};
use crate::sync_client;
use crate::v2_downloads::{
    DownloadPlanRequest, DownloadPlanResponse, ExecuteDownloadRequest, ExecuteDownloadResponse,
    ExecuteRestoreV2Request, ExecuteRestoreV2Response, RestorePlanRequest, RestorePlanResponse,
};
use std::sync::Arc;
use tauri::State;
use vault_core::{
    AppSettings, AssetGraphResponse, AssetRecord, CommitManifestResponse, CreateCommitV2Result,
    LibraryTree, MergeCommitInput, MergeCommitResult, MergePreviewResponse, PruneEmptyReport,
    RefRecord, RestoreReport, VariantSummary, Version,
};

async fn run_cmd<F, T>(f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, crate::service::ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("Task join error: {e}"))?
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn get_library_tree(state: State<'_, Arc<AppState>>) -> Result<LibraryTree, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_library_tree()).await
}

#[tauri::command]
pub async fn scan_workspace(
    state: State<'_, Arc<AppState>>,
    workspace_root: Option<String>,
) -> Result<ScanSummaryResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.scan_workspace(ScanWorkspaceRequest { workspace_root })).await
}

#[tauri::command]
pub async fn get_variant_detail(
    state: State<'_, Arc<AppState>>,
    variant_id: String,
) -> Result<VariantDetailResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_variant_detail(&variant_id)).await
}

#[tauri::command]
pub async fn create_version(
    state: State<'_, Arc<AppState>>,
    variant_id: String,
    request: CreateVersionHttpRequest,
) -> Result<Version, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_version(&variant_id, request)).await
}

#[tauri::command]
pub async fn restore_version(
    state: State<'_, Arc<AppState>>,
    version_id: String,
    request: RestoreVersionHttpRequest,
) -> Result<RestoreReport, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.restore_version(&version_id, request)).await
}

#[tauri::command]
pub async fn set_version_release(
    state: State<'_, Arc<AppState>>,
    version_id: String,
    is_release: bool,
) -> Result<Version, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.set_version_release(&version_id, is_release)).await
}

#[tauri::command]
pub async fn compare_versions(
    state: State<'_, Arc<AppState>>,
    from_version_id: String,
    to_version_id: String,
) -> Result<VersionCompareResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.compare_versions(CompareVersionsRequest {
            from_version_id,
            to_version_id,
        })
    })
    .await
}

#[tauri::command]
pub async fn get_version_textures(
    state: State<'_, Arc<AppState>>,
    version_id: String,
) -> Result<Vec<TextureItemDto>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_version_textures(&version_id)).await
}

#[tauri::command]
pub async fn import_savepoints(
    state: State<'_, Arc<AppState>>,
    variant_id: String,
) -> Result<ImportSavePointsResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.import_savepoints(&variant_id)).await
}

#[tauri::command]
pub async fn launch_external_app(
    state: State<'_, Arc<AppState>>,
    app: String,
    target_path: String,
) -> Result<LaunchExternalResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.launch_external_app(LaunchExternalRequest { app, target_path })).await
}

#[tauri::command]
pub async fn export_release_package(
    state: State<'_, Arc<AppState>>,
    version_id: String,
    request: ExportReleaseHttpRequest,
) -> Result<ExportReleaseResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.export_release_package(&version_id, request)).await
}

#[tauri::command]
pub async fn get_settings(state: State<'_, Arc<AppState>>) -> Result<AppSettings, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_settings()).await
}

#[tauri::command]
pub async fn update_settings(
    state: State<'_, Arc<AppState>>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.update_settings(settings)).await
}

#[tauri::command]
pub async fn verify_vault(
    state: State<'_, Arc<AppState>>,
) -> Result<VaultVerifyResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.verify_vault()).await
}

#[tauri::command]
pub async fn generate_thumbnails(
    state: State<'_, Arc<AppState>>,
    variant_id: Option<String>,
    mode: Option<String>,
    force: Option<bool>,
) -> Result<GenerateThumbnailsResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.generate_thumbnails(GenerateThumbnailsRequest {
            variant_id,
            mode,
            force,
        })
    })
    .await
}

#[tauri::command]
pub async fn test_nas_connection(
    state: State<'_, Arc<AppState>>,
    remote_url: Option<String>,
    api_token: Option<String>,
) -> Result<SyncTestResponse, String> {
    let s = Arc::clone(state.inner());
    sync_client::test_nas_connection(
        s,
        SyncTestRequest {
            remote_url,
            api_token,
        },
    )
    .await
    .map_err(|e| e.message)
}

#[tauri::command]
pub async fn push_version_to_nas(
    state: State<'_, Arc<AppState>>,
    version_id: String,
    remote_url: Option<String>,
    api_token: Option<String>,
) -> Result<SyncPushResponse, String> {
    let s = Arc::clone(state.inner());
    sync_client::push_version_to_nas(
        s,
        SyncPushRequest {
            version_id,
            remote_url,
            api_token,
        },
    )
    .await
    .map_err(|e| e.message)
}

#[tauri::command]
pub async fn pull_version_from_nas(
    state: State<'_, Arc<AppState>>,
    request: SyncPullRequest,
) -> Result<SyncPullResponse, String> {
    let s = Arc::clone(state.inner());
    sync_client::pull_version_from_nas(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn update_variant(
    state: State<'_, Arc<AppState>>,
    variant_id: String,
    request: UpdateVariantHttpRequest,
) -> Result<VariantSummary, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.update_variant(&variant_id, request)).await
}

#[tauri::command]
pub async fn delete_variant(
    state: State<'_, Arc<AppState>>,
    variant_id: String,
    force: Option<bool>,
) -> Result<DeleteVariantResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.delete_variant(&variant_id, force.unwrap_or(false))).await
}

#[tauri::command]
pub async fn prune_empty_variants(
    state: State<'_, Arc<AppState>>,
) -> Result<PruneEmptyReport, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.prune_empty_variants()).await
}

#[tauri::command]
pub async fn get_capabilities_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<CapabilitiesV2Response, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.capabilities_v2()).await
}

#[tauri::command]
pub async fn list_assets_v2(state: State<'_, Arc<AppState>>) -> Result<Vec<AssetRecord>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_assets_v2()).await
}

#[tauri::command]
pub async fn get_asset_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
) -> Result<AssetRecord, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_asset_v2(&asset_id)).await
}

#[tauri::command]
pub async fn get_asset_graph(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
) -> Result<AssetGraphResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_asset_graph_v2(&asset_id)).await
}

#[tauri::command]
pub async fn get_asset_graph_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
) -> Result<AssetGraphResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_asset_graph_v2(&asset_id)).await
}

#[tauri::command]
pub async fn create_ref_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: CreateRefV2Request,
) -> Result<RefRecord, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_ref_v2(&asset_id, request)).await
}

#[tauri::command]
pub async fn delete_ref_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    kind: String,
    name: String,
) -> Result<DeleteRefV2Response, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.delete_ref_v2(&asset_id, &kind, &name)).await
}

#[tauri::command]
pub async fn create_commit_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: CreateCommitV2HttpRequest,
) -> Result<CreateCommitV2Result, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_commit_v2(&asset_id, request)).await
}

#[tauri::command]
pub async fn preview_merge_v2(
    state: State<'_, Arc<AppState>>,
    request: MergePreviewV2Request,
) -> Result<MergePreviewResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.preview_merge_v2(request)).await
}

#[tauri::command]
pub async fn commit_merge_v2(
    state: State<'_, Arc<AppState>>,
    request: MergeCommitInput,
) -> Result<MergeCommitResult, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.commit_merge_v2(request)).await
}

#[tauri::command]
pub async fn get_commit_manifest_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
) -> Result<CommitManifestResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_commit_manifest_v2(&commit_id)).await
}

#[tauri::command]
pub async fn create_download_plan_v2(
    state: State<'_, Arc<AppState>>,
    request: DownloadPlanRequest,
) -> Result<DownloadPlanResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_download_plan_v2(request)).await
}

#[tauri::command]
pub async fn execute_download_v2(
    state: State<'_, Arc<AppState>>,
    plan_id: Option<String>,
    request: Option<ExecuteDownloadRequest>,
) -> Result<ExecuteDownloadResponse, String> {
    let resolved_plan_id = plan_id
        .or_else(|| request.map(|r| r.plan_id))
        .ok_or_else(|| "planId is required".to_string())?;
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.execute_download_v2(ExecuteDownloadRequest {
            plan_id: resolved_plan_id,
        })
    })
    .await
}

#[tauri::command]
pub async fn create_restore_plan_v2(
    state: State<'_, Arc<AppState>>,
    request: RestorePlanRequest,
) -> Result<RestorePlanResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_restore_plan_v2(request)).await
}

#[tauri::command]
pub async fn execute_restore_v2(
    state: State<'_, Arc<AppState>>,
    request: ExecuteRestoreV2Request,
) -> Result<ExecuteRestoreV2Response, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.execute_restore_v2(request)).await
}
