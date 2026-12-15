use crate::api_types::{
    CompareVersionsRequest, CreateVersionHttpRequest, ExportReleaseHttpRequest,
    ExportReleaseResponse, GenerateThumbnailsRequest, GenerateThumbnailsResponse,
    ImportSavePointsResponse, LaunchExternalRequest, LaunchExternalResponse,
    RestoreVersionHttpRequest, ScanSummaryResponse, ScanWorkspaceRequest, SyncPullRequest,
    SyncPullResponse, SyncPushRequest, SyncPushResponse, SyncTestRequest, SyncTestResponse,
    TextureItemDto, VaultVerifyResponse,
};
use crate::service::{AppState, VariantDetailResponse, VersionCompareResponse};
use crate::sync_client;
use std::sync::Arc;
use tauri::State;
use vault_core::{AppSettings, LibraryTree, RestoreReport, Version};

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
