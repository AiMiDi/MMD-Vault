use crate::api_types::{
    CapabilitiesV2Response, CommitPreviewSourcesResponse, CompareVersionsRequest,
    CreateCommitV2HttpRequest, CreateRefV2Request, CreateVersionHttpRequest,
    DeleteCategoryHttpResponse, DeleteRefV2Response, DeleteVariantResponse,
    DeleteVersionsV2HttpRequest, ExportReleaseHttpRequest, ExportReleaseResponse, GcV2HttpRequest,
    GenerateCommitPreviewGlbRequest, GeneratePreviewGlbResponse, GenerateThumbnailsRequest,
    GenerateThumbnailsResponse, ImportSavePointsResponse, LaunchExternalRequest,
    LaunchExternalResponse, MarkShadowSyncedRequest, MergePreviewV2Request,
    PartSlotRegistryResponse, RestoreVersionHttpRequest, ScanSummaryResponse, ScanWorkspaceRequest,
    SetAssetCategoriesHttpResponse, StartAsyncPushResponse, StorageEstimateHttpRequest,
    StorageEstimateHttpResponse, StorageStatsHttpResponse, SyncPullRequest, SyncPullResponse,
    SyncPushRequest, SyncPushResponse, SyncTestRequest, SyncTestResponse, TextureItemDto,
    UpdatePartSlotsRequest, UpdateVariantHttpRequest, VaultVerifyResponse,
    VerifyCommitAssemblyRequest,
};
use crate::service::{AppState, VariantDetailResponse, VersionCompareResponse};
use crate::sync_client;
use crate::v2_assemblies::{
    BuildAssemblyRequest, BuildAssemblyResponse, CreateAdaptationRequest, CreateAdaptationResponse,
    JobStatusDto, ResolveAssemblyRequest, ResolveAssemblyResponse, SaveAssemblyRequest,
    SaveAssemblyResponse,
};
use crate::v2_branch_compose::{
    BranchCompositionsListResponse, BranchSyncPreviewHttpResponse, BranchSyncResultHttpResponse,
    DeleteBranchCompositionResponse, ExecuteBranchSyncRequest, PreviewBranchSyncRequest,
    PropagateBranchSyncRequest, UpsertBranchCompositionResponse,
};
use crate::v2_downloads::{
    DownloadPlanRequest, DownloadPlanResponse, ExecuteDownloadRequest, ExecuteDownloadResponse,
    ExecuteRestoreV2Request, ExecuteRestoreV2Response, RestorePlanRequest, RestorePlanResponse,
};
use crate::v2_m4l::{
    CompatibilityPreviewRequest, CompatibilityPreviewResponse, FileAnalysisResponse,
};
use crate::v2_media::{
    AudioInfoResponse, AudioPairingCandidateDto, MediaTracksResponse, PreviewAudioPairingsRequest,
    SaveMediaTracksRequest, SaveMediaTracksResponse,
};
use crate::v2_parts::{
    ExtractPartRequest, ExtractPartResponse, IndexPartsRequest, IndexPartsResponse,
    SearchPartsQuery,
};
use crate::v2_preview3d::{Preview3dQuery, Preview3dResponse};
use crate::v2_references::{
    CreateReferenceRequest, CreateReferenceVersionRequest, ListReferencesQuery,
    ReferenceListResponse, ReferenceSetDto, ReferenceTypeLabelsResponse, ReferenceVersionDetailDto,
    ReferenceVersionListResponse, RestoreReferenceVersionRequest, UpdateReferenceRequest,
    UpdateReferenceTypeLabelsRequest, UpdateReferenceVersionRequest,
};
use crate::v2_workspace_service::{
    drain_outbox_to_remote, probe_remote_verification_context, probe_workspace_remote_contexts,
    ApplyShelfHttpRequest, ApplyShelfHttpResponse, BindOrFetchWorkspaceHttpRequest,
    BindOrFetchWorkspaceHttpResponse, CreateShelfHttpRequest, OutboxSyncHttpRequest,
    OutboxSyncHttpResponse, ShelfEntryDto, WorkspaceActionPlanHttpRequest,
    WorkspaceApplyHttpRequest, WorkspaceApplyHttpResponse, WorkspacePlanHttpResponse,
    WorkspaceStatusHttpResponse, WorkspaceSubmitHttpRequest, WorkspaceSubmitHttpResponse,
    WorkspaceSummaryDto,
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
    cf_access_client_id: Option<String>,
    cf_access_client_secret: Option<String>,
) -> Result<SyncTestResponse, String> {
    let s = Arc::clone(state.inner());
    sync_client::test_nas_connection(
        s,
        SyncTestRequest {
            remote_url,
            api_token,
            cf_access_client_id,
            cf_access_client_secret,
        },
    )
    .await
    .map_err(|e| e.message)
}

#[tauri::command]
pub async fn run_nas_speedtest_v2(
    state: State<'_, Arc<AppState>>,
    request: Option<crate::v2_nettest::SpeedtestRequest>,
) -> Result<crate::v2_nettest::SpeedtestResponse, String> {
    let s = Arc::clone(state.inner());
    crate::v2_nettest::run_nas_speedtest(s, request.unwrap_or_default())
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
pub async fn start_push_version_to_nas(
    state: State<'_, Arc<AppState>>,
    version_id: String,
    remote_url: Option<String>,
    api_token: Option<String>,
) -> Result<StartAsyncPushResponse, String> {
    let s = Arc::clone(state.inner());
    sync_client::start_push_version_to_nas_async(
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

// -----------------------------------------------------------------------------
// Wave 2 Tauri v2 Commands (M2W Workspace, M3G Storage Stats, M4L Compat)
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn list_workspaces_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<WorkspaceSummaryDto>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_workspaces_v2()).await
}

#[tauri::command]
pub async fn bind_or_fetch_workspace_v2(
    state: State<'_, Arc<AppState>>,
    request: BindOrFetchWorkspaceHttpRequest,
) -> Result<BindOrFetchWorkspaceHttpResponse, String> {
    let s = Arc::clone(state.inner());
    let ctx = vault_core::RemoteVerificationContext::default();
    run_cmd(move || s.bind_or_fetch_workspace_v2(request, &ctx)).await
}

async fn resolve_tauri_remote_ctx(
    state: &Arc<AppState>,
    ws_or_copy_id: &str,
    explicit_copy_id: Option<&str>,
) -> vault_core::RemoteVerificationContext {
    let s = Arc::clone(state);
    let wid = ws_or_copy_id.to_string();
    let cid = explicit_copy_id.map(ToOwned::to_owned);
    let meta = tokio::task::spawn_blocking(move || {
        let settings = s.get_settings().ok()?;
        let copy = s.resolve_working_copy_meta(&wid, cid.as_deref()).ok();
        Some((settings, copy))
    })
    .await
    .ok()
    .flatten();
    if let Some((settings, Some(copy))) = meta {
        let auth = crate::sync_client::RemoteAuthHeaders::from_settings(
            &settings,
            None,
            None,
            None,
        );
        probe_remote_verification_context(
            &settings.remote_vault_url,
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

#[tauri::command]
pub async fn get_workspace_status_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
) -> Result<WorkspaceStatusHttpResponse, String> {
    let s = Arc::clone(state.inner());
    let (remote_configured, remote_reachable, per_copy_ctxs) =
        probe_workspace_remote_contexts(&s, &workspace_id, None, None).await;
    run_cmd(move || {
        s.get_workspace_status_v2(
            &workspace_id,
            false,
            remote_configured,
            remote_reachable,
            &per_copy_ctxs,
        )
    })
    .await
}

#[tauri::command]
pub async fn refresh_workspace_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
) -> Result<WorkspaceStatusHttpResponse, String> {
    let s = Arc::clone(state.inner());
    let (remote_configured, remote_reachable, per_copy_ctxs) =
        probe_workspace_remote_contexts(&s, &workspace_id, None, None).await;
    run_cmd(move || {
        s.get_workspace_status_v2(
            &workspace_id,
            true,
            remote_configured,
            remote_reachable,
            &per_copy_ctxs,
        )
    })
    .await
}

#[tauri::command]
pub async fn plan_workspace_action_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
    request: WorkspaceActionPlanHttpRequest,
) -> Result<WorkspacePlanHttpResponse, String> {
    let s = Arc::clone(state.inner());
    let ctx = resolve_tauri_remote_ctx(&s, &workspace_id, request.copy_id.as_deref()).await;
    run_cmd(move || s.plan_workspace_action_v2(&workspace_id, request, &ctx)).await
}

#[tauri::command]
pub async fn apply_workspace_plan_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
    plan_id: String,
) -> Result<WorkspaceApplyHttpResponse, String> {
    let s = Arc::clone(state.inner());
    let copy_id = s
        .get_frozen_workspace_plan(&plan_id)
        .ok()
        .map(|p| p.core_plan.copy_id);
    let ctx = resolve_tauri_remote_ctx(&s, &workspace_id, copy_id.as_deref()).await;
    run_cmd(move || {
        s.apply_workspace_plan_v2(
            WorkspaceApplyHttpRequest {
                plan_id,
                remote_url: None,
                api_token: None,
            },
            &ctx,
        )
    })
    .await
}

#[tauri::command]
pub async fn submit_workspace_changes_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
    request: WorkspaceSubmitHttpRequest,
) -> Result<WorkspaceSubmitHttpResponse, String> {
    let s = Arc::clone(state.inner());
    let push_to_nas = request.push_to_nas;
    let rurl = request.remote_url.clone();
    let rtok = request.api_token.clone();
    let ctx = vault_core::RemoteVerificationContext::default();
    let s_bg = Arc::clone(&s);
    let (copy_id, mut resp) =
        run_cmd(move || s_bg.submit_workspace_changes_local_v2(&workspace_id, request, &ctx))
            .await?;
    if push_to_nas {
        if let Ok(sync_res) = drain_outbox_to_remote(s, copy_id, rurl, rtok).await {
            resp.uploaded_bytes = sync_res.uploaded_bytes;
            if let Some(entry) = sync_res.outbox.iter().find(|o| o.id == resp.outbox_id) {
                resp.outbox_status = entry.status.clone();
                resp.error_code = entry.error_code.clone();
                resp.error_message = entry.error_message.clone();
            }
        }
    }
    Ok(resp)
}

#[tauri::command]
pub async fn sync_workspace_outbox_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
    request: Option<OutboxSyncHttpRequest>,
) -> Result<OutboxSyncHttpResponse, String> {
    let req = request.unwrap_or_default();
    let target = req
        .copy_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&workspace_id)
        .to_string();
    drain_outbox_to_remote(Arc::clone(state.inner()), target, req.remote_url, req.api_token)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn list_shelves_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
) -> Result<Vec<ShelfEntryDto>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_shelves_v2(&workspace_id)).await
}

#[tauri::command]
pub async fn create_shelf_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
    request: CreateShelfHttpRequest,
) -> Result<ShelfEntryDto, String> {
    let s = Arc::clone(state.inner());
    let ctx = vault_core::RemoteVerificationContext::default();
    run_cmd(move || s.create_shelf_v2(&workspace_id, request, &ctx)).await
}

#[tauri::command]
pub async fn apply_shelf_v2(
    state: State<'_, Arc<AppState>>,
    workspace_id: String,
    shelf_id: String,
    drop_after_apply: Option<bool>,
) -> Result<ApplyShelfHttpResponse, String> {
    let s = Arc::clone(state.inner());
    let ctx = vault_core::RemoteVerificationContext::default();
    run_cmd(move || {
        s.apply_shelf_v2(
            &workspace_id,
            &shelf_id,
            ApplyShelfHttpRequest {
                drop_after_apply: drop_after_apply.unwrap_or(false),
            },
            &ctx,
        )
    })
    .await
}

#[tauri::command]
pub async fn get_storage_stats_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<StorageStatsHttpResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.storage_stats_v2()).await
}

#[tauri::command]
pub async fn estimate_storage_v2(
    state: State<'_, Arc<AppState>>,
    request: StorageEstimateHttpRequest,
) -> Result<StorageEstimateHttpResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.estimate_storage_v2(request)).await
}

#[tauri::command]
pub async fn gc_vault_v2(
    state: State<'_, Arc<AppState>>,
    dry_run: Option<bool>,
) -> Result<vault_core::GcV2Report, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.gc_v2(GcV2HttpRequest {
            dry_run: dry_run.unwrap_or(true),
        })
    })
    .await
}

#[tauri::command]
pub async fn delete_versions_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: DeleteVersionsV2HttpRequest,
) -> Result<vault_core::DeleteVersionsReport, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.delete_versions_v2(&asset_id, request)).await
}

#[tauri::command]
pub async fn resolve_ai_ref_v2(
    state: State<'_, Arc<AppState>>,
    raw_ref: String,
) -> Result<crate::v2_airef::ResolvedAiRefResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.resolve_ai_ref_v2(&raw_ref)).await
}

#[tauri::command]
pub async fn preview_compatibility_v2(
    state: State<'_, Arc<AppState>>,
    request: CompatibilityPreviewRequest,
) -> Result<CompatibilityPreviewResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.preview_compatibility_v2(request)).await
}

#[tauri::command]
pub async fn get_file_analysis_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
    file_id: String,
) -> Result<FileAnalysisResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.analyze_commit_file_v2(&commit_id, &file_id)).await
}

// -----------------------------------------------------------------------------
// Wave 3 Tauri v2 Commands (M4–M9 + Custom Categories #108)
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn index_parts_v2(
    state: State<'_, Arc<AppState>>,
    request: IndexPartsRequest,
) -> Result<IndexPartsResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.index_parts_v2(request)).await
}

#[tauri::command]
pub async fn search_parts_v2(
    state: State<'_, Arc<AppState>>,
    query: Option<SearchPartsQuery>,
) -> Result<Vec<vault_core::PartWardrobeItem>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.search_parts_v2(query.unwrap_or_default())).await
}

#[tauri::command]
pub async fn update_part_binding_v2(
    state: State<'_, Arc<AppState>>,
    part_id: String,
    request: vault_core::UpdatePartBindingInput,
) -> Result<vault_core::PartWardrobeItem, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.update_part_binding_v2(&part_id, request)).await
}

#[tauri::command]
pub async fn extract_part_v2(
    state: State<'_, Arc<AppState>>,
    part_id: String,
    request: Option<ExtractPartRequest>,
) -> Result<ExtractPartResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.extract_part_v2(&part_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn get_media_tracks_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
) -> Result<MediaTracksResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_media_tracks_v2(&asset_id)).await
}

#[tauri::command]
pub async fn preview_audio_pairings_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
) -> Result<Vec<AudioPairingCandidateDto>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.preview_audio_pairings_v2(PreviewAudioPairingsRequest {
            commit_id,
            extra_audio_commit_ids: Vec::new(),
        })
    })
    .await
}

#[tauri::command]
pub async fn save_media_tracks_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: SaveMediaTracksRequest,
) -> Result<SaveMediaTracksResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.save_media_tracks_v2(&asset_id, request)).await
}

#[tauri::command]
pub async fn get_audio_info_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
    file_id: String,
) -> Result<AudioInfoResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_audio_info_v2(&commit_id, &file_id)).await
}

#[tauri::command]
pub async fn get_preview_3d_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
    file_id: Option<String>,
    compare_commit_id: Option<String>,
    compare_file_id: Option<String>,
) -> Result<Preview3dResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.get_preview_3d_v2(
            &commit_id,
            Preview3dQuery {
                file_id,
                compare_commit_id,
                compare_file_id,
            },
        )
    })
    .await
}

#[tauri::command]
pub async fn get_commit_preview_sources_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
) -> Result<CommitPreviewSourcesResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_commit_preview_sources_v2(&commit_id)).await
}

#[tauri::command]
pub async fn generate_commit_preview_glb_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
    request: Option<GenerateCommitPreviewGlbRequest>,
) -> Result<GeneratePreviewGlbResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.generate_commit_preview_glb_v2(&commit_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn resolve_assembly_v2(
    state: State<'_, Arc<AppState>>,
    request: ResolveAssemblyRequest,
) -> Result<ResolveAssemblyResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.resolve_assembly_v2(request)).await
}

#[tauri::command]
pub async fn save_assembly_v2(
    state: State<'_, Arc<AppState>>,
    request: SaveAssemblyRequest,
) -> Result<SaveAssemblyResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.save_assembly_v2(request)).await
}

#[tauri::command]
pub async fn build_assembly_v2(
    state: State<'_, Arc<AppState>>,
    request: BuildAssemblyRequest,
) -> Result<BuildAssemblyResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.build_assembly_v2(request)).await
}

#[tauri::command]
pub async fn create_adaptation_v2(
    state: State<'_, Arc<AppState>>,
    request: CreateAdaptationRequest,
) -> Result<CreateAdaptationResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_adaptation_v2(request)).await
}

#[tauri::command]
pub async fn list_jobs_v2(
    state: State<'_, Arc<AppState>>,
    limit: Option<usize>,
) -> Result<Vec<JobStatusDto>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_jobs_v2(limit)).await
}

#[tauri::command]
pub async fn get_job_v2(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<JobStatusDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_job_v2(&job_id)).await
}

#[tauri::command]
pub async fn cancel_job_v2(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<JobStatusDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.cancel_job_v2(&job_id)).await
}

#[tauri::command]
pub async fn list_saved_assemblies_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<vault_core::SavedAssemblySummary>, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_saved_assemblies_v2()).await
}

#[tauri::command]
pub async fn list_branch_compositions_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
) -> Result<BranchCompositionsListResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_branch_compositions_v2(&asset_id)).await
}

#[tauri::command]
pub async fn upsert_branch_composition_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: vault_core::UpsertBranchCompositionInput,
) -> Result<UpsertBranchCompositionResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.upsert_branch_composition_v2(&asset_id, request)).await
}

#[tauri::command]
pub async fn delete_branch_composition_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    comp_id: String,
) -> Result<DeleteBranchCompositionResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.delete_branch_composition_v2(&asset_id, &comp_id)).await
}

#[tauri::command]
pub async fn get_part_slots_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<PartSlotRegistryResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_part_slots_v2()).await
}

#[tauri::command]
pub async fn save_part_slots_v2(
    state: State<'_, Arc<AppState>>,
    request: UpdatePartSlotsRequest,
) -> Result<PartSlotRegistryResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.save_part_slots_v2(request)).await
}

#[tauri::command]
pub async fn verify_commit_assembly_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
    request: Option<VerifyCommitAssemblyRequest>,
) -> Result<vault_core::AssemblyConsistencyReport, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.verify_commit_assembly_v2(&commit_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn preview_branch_sync_v2(
    state: State<'_, Arc<AppState>>,
    comp_id: String,
    request: Option<PreviewBranchSyncRequest>,
) -> Result<BranchSyncPreviewHttpResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.preview_branch_sync_v2(&comp_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn execute_branch_sync_v2(
    state: State<'_, Arc<AppState>>,
    comp_id: String,
    request: Option<ExecuteBranchSyncRequest>,
) -> Result<BranchSyncResultHttpResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.execute_branch_sync_v2(&comp_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn propagate_branch_sync_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: Option<PropagateBranchSyncRequest>,
) -> Result<vault_core::PropagateSyncResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.propagate_branch_sync_v2(&asset_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn mark_shadow_synced_v2(
    state: State<'_, Arc<AppState>>,
    comp_id: String,
    request: Option<MarkShadowSyncedRequest>,
) -> Result<vault_core::BranchCompositionSummary, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.mark_shadow_synced_v2(&comp_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn list_categories_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<vault_core::CategoriesListResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_categories_v2()).await
}

#[tauri::command]
pub async fn create_category_v2(
    state: State<'_, Arc<AppState>>,
    request: vault_core::CreateCategoryInput,
) -> Result<vault_core::CategoryRecord, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_category_v2(request)).await
}

#[tauri::command]
pub async fn update_category_v2(
    state: State<'_, Arc<AppState>>,
    category_id: String,
    request: vault_core::UpdateCategoryInput,
) -> Result<vault_core::CategoryRecord, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.update_category_v2(&category_id, request)).await
}

#[tauri::command]
pub async fn delete_category_v2(
    state: State<'_, Arc<AppState>>,
    category_id: String,
) -> Result<DeleteCategoryHttpResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.delete_category_v2(&category_id)).await
}

#[tauri::command]
pub async fn set_asset_categories_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: vault_core::SetAssetCategoriesInput,
) -> Result<SetAssetCategoriesHttpResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.set_asset_categories_v2(&asset_id, request)).await
}

#[tauri::command]
pub async fn batch_assign_category_v2(
    state: State<'_, Arc<AppState>>,
    request: vault_core::BatchAssignCategoryInput,
) -> Result<vault_core::BatchAssignCategoryResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.batch_assign_category_v2(request)).await
}

#[tauri::command]
pub async fn list_references_v2(
    state: State<'_, Arc<AppState>>,
    query: Option<ListReferencesQuery>,
) -> Result<ReferenceListResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_references_v2(query.unwrap_or_default())).await
}

#[tauri::command]
pub async fn get_reference_type_labels_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<ReferenceTypeLabelsResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_reference_type_labels_v2()).await
}

#[tauri::command]
pub async fn update_reference_type_labels_v2(
    state: State<'_, Arc<AppState>>,
    request: UpdateReferenceTypeLabelsRequest,
) -> Result<ReferenceTypeLabelsResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.update_reference_type_labels_v2(request)).await
}

#[tauri::command]
pub async fn create_reference_v2(
    state: State<'_, Arc<AppState>>,
    request: CreateReferenceRequest,
) -> Result<ReferenceSetDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_reference_v2(request)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn upload_reference_image_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    bytes: Vec<u8>,
    file_name: Option<String>,
    content_type: Option<String>,
    message: Option<String>,
    version_label: Option<String>,
    replace_existing: Option<bool>,
) -> Result<ReferenceSetDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.upload_reference_image_v2(
            &asset_id,
            &bytes,
            file_name.as_deref(),
            content_type.as_deref(),
            message.as_deref(),
            version_label.as_deref(),
            replace_existing.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn update_reference_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: UpdateReferenceRequest,
) -> Result<ReferenceSetDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.update_reference_v2(&asset_id, request)).await
}

#[tauri::command]
pub async fn delete_reference_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
) -> Result<DeleteVariantResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.delete_reference_v2(&asset_id)).await
}

#[tauri::command]
pub async fn delete_reference_image_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    file_id: String,
) -> Result<ReferenceSetDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.delete_reference_image_v2(&asset_id, &file_id)).await
}

#[tauri::command]
pub async fn list_reference_versions_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
) -> Result<ReferenceVersionListResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.list_reference_versions_v2(&asset_id)).await
}

#[tauri::command]
pub async fn get_reference_version_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    version_id: String,
) -> Result<ReferenceVersionDetailDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.get_reference_version_v2(&asset_id, &version_id)).await
}

#[tauri::command]
pub async fn create_reference_version_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    request: Option<CreateReferenceVersionRequest>,
) -> Result<ReferenceSetDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.create_reference_version_v2(&asset_id, request.unwrap_or_default())).await
}

#[tauri::command]
pub async fn update_reference_version_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    version_id: String,
    request: UpdateReferenceVersionRequest,
) -> Result<ReferenceVersionDetailDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || s.update_reference_version_v2(&asset_id, &version_id, request)).await
}

#[tauri::command]
pub async fn restore_reference_version_v2(
    state: State<'_, Arc<AppState>>,
    asset_id: String,
    version_id: String,
    request: Option<RestoreReferenceVersionRequest>,
) -> Result<ReferenceSetDto, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        s.restore_reference_version_v2(&asset_id, &version_id, request.unwrap_or_default())
    })
    .await
}

#[tauri::command]
pub async fn check_desktop_update(
    state: State<'_, Arc<AppState>>,
    prefer_source: Option<String>,
) -> Result<crate::desktop_updater::DesktopUpdateCheckResult, String> {
    let s = Arc::clone(state.inner());
    crate::desktop_updater::check_desktop_update(s, prefer_source)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn get_desktop_update_status(
) -> Result<crate::desktop_updater::DesktopUpdateProgress, String> {
    Ok(crate::desktop_updater::get_desktop_update_status())
}

#[tauri::command]
pub async fn start_desktop_self_update(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    request: Option<crate::desktop_updater::DesktopUpdateStartRequest>,
) -> Result<crate::desktop_updater::DesktopUpdateProgress, String> {
    let s = Arc::clone(state.inner());
    let req = request.unwrap_or_default();
    crate::desktop_updater::start_desktop_self_update_with_exit(
        s,
        req,
        Box::new(move || {
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                std::process::exit(0);
            });
            app.exit(0);
        }),
    )
    .await
}

#[tauri::command]
pub async fn get_live_transfer_status(
    state: State<'_, Arc<AppState>>,
) -> Result<crate::transfer_telemetry::LiveTransferStatus, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || Ok(s.live_transfer_status())).await
}

#[tauri::command]
pub async fn detect_local_software_paths(
    state: State<'_, Arc<AppState>>,
) -> Result<crate::v2_mirror::DetectedSoftwarePaths, String> {
    if state.inner().runtime_mode() == "docker" {
        return Err("服务端 (Docker) 模式不支持探测本地桌面软件路径".to_string());
    }
    let s = Arc::clone(state.inner());
    run_cmd(move || Ok(crate::v2_mirror::detect_local_software_paths_with_state(&s))).await
}

#[tauri::command]
pub async fn pin_and_cache_to_local(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_mirror::PinCacheRequest,
) -> Result<crate::v2_mirror::PinCacheResponse, String> {
    let s = Arc::clone(state.inner());
    crate::v2_mirror::pin_and_cache_to_local(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn get_mirror_config_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let s = Arc::clone(state.inner());
    crate::v2_mirror::get_mirror_config_json(&s)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn save_mirror_config_v2(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_mirror::MirrorConfigUpdateRequest,
) -> Result<serde_json::Value, String> {
    let s = Arc::clone(state.inner());
    crate::v2_mirror::save_mirror_config_json(&s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn get_mirror_status_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let s = Arc::clone(state.inner());
    crate::v2_mirror::get_mirror_status_json(&s)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn trigger_mirror_sync_v2(
    state: State<'_, Arc<AppState>>,
    request: Option<crate::v2_mirror::TriggerMirrorSyncRequest>,
) -> Result<serde_json::Value, String> {
    let s = Arc::clone(state.inner());
    let req = request.unwrap_or_default();
    crate::v2_mirror::trigger_mirror_sync_json(&s, req.direction, req.include_skills, req.hydrate_pinned)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn hydrate_mirror_commit_v2(
    state: State<'_, Arc<AppState>>,
    commit_id: String,
) -> Result<serde_json::Value, String> {
    let s = Arc::clone(state.inner());
    crate::v2_mirror::hydrate_commit_from_remote(&s, &commit_id)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn evict_mirror_cache_v2(
    state: State<'_, Arc<AppState>>,
    request: Option<crate::v2_mirror::EvictCacheRequest>,
) -> Result<serde_json::Value, String> {
    let s = Arc::clone(state.inner());
    crate::v2_mirror::evict_mirror_cache_json(&s, request.unwrap_or_default())
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn list_local_tool_bundles_v2(
    state: State<'_, Arc<AppState>>,
    kind: Option<String>,
    include_deleted: Option<bool>,
) -> Result<crate::v2_tools::ToolListResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        crate::v2_tools::list_tool_bundles_sync(
            &s,
            kind.as_deref(),
            include_deleted.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn get_local_tool_bundle_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    revision_no: Option<u64>,
) -> Result<vault_core::ToolBundleDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_tools::get_tool_bundle_sync(&s, &slug, revision_no, false)).await
}

#[tauri::command]
pub async fn delete_local_tool_bundle_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
) -> Result<crate::v2_tools::DeleteToolResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_tools::delete_tool_bundle_sync(&s, &slug)).await
}

#[tauri::command]
pub async fn discover_local_tool_sources_v2(
    state: State<'_, Arc<AppState>>,
) -> Result<crate::v2_tools::LocalToolDiscoveryResult, String> {
    if state.inner().runtime_mode() == "docker" {
        return Err("服务端 (Docker) 模式不支持探测本机工具与插件目录".to_string());
    }
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_tools::discover_local_tool_sources(&s)).await
}

#[tauri::command]
pub async fn pack_and_upload_tool_bundle_v2(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_tools::PackUploadToolRequest,
) -> Result<crate::v2_tools::PackUploadToolResult, String> {
    let s = Arc::clone(state.inner());
    crate::v2_tools::pack_and_upload_tool_bundle(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn preview_tool_bundle_align_v2(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_tools::ToolAlignRequest,
) -> Result<crate::v2_tools::ToolAlignPreview, String> {
    let s = Arc::clone(state.inner());
    crate::v2_tools::preview_tool_bundle_align(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn apply_tool_bundle_align_v2(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_tools::ToolAlignRequest,
) -> Result<crate::v2_tools::ToolAlignApplyResult, String> {
    let s = Arc::clone(state.inner());
    crate::v2_tools::apply_tool_bundle_align(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub fn get_local_api_base_url(state: State<'_, Arc<AppState>>) -> String {
    format!("http://127.0.0.1:{}", state.inner().actual_http_port())
}

#[tauri::command]
pub async fn cancel_transfer_task(
    state: State<'_, Arc<AppState>>,
    task_id: String,
) -> Result<crate::v2_tools::CancelTransferTaskResponse, String> {
    crate::v2_tools::cancel_transfer_task_by_id(state.inner(), &task_id)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn list_local_projects_v2(
    state: State<'_, Arc<AppState>>,
    project_type: Option<String>,
    status: Option<String>,
    query: Option<String>,
    include_deleted: Option<bool>,
) -> Result<crate::v2_projects::ProjectListResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        crate::v2_projects::list_projects_sync(
            &s,
            project_type.as_deref(),
            status.as_deref(),
            query.as_deref(),
            include_deleted.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn get_local_project_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    revision_no: Option<u64>,
    include_deleted: Option<bool>,
) -> Result<vault_core::ProjectDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        crate::v2_projects::get_project_sync(
            &s,
            &slug,
            revision_no,
            include_deleted.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn save_local_project_meta_v2(
    state: State<'_, Arc<AppState>>,
    request: vault_core::UpsertProjectMetaInput,
) -> Result<vault_core::ProjectDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::upsert_project_meta_sync(&s, request)).await
}

#[tauri::command]
pub async fn delete_local_project_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
) -> Result<crate::v2_projects::DeleteProjectResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::delete_project_sync(&s, &slug)).await
}

#[tauri::command]
pub async fn upsert_local_project_reference_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    request: vault_core::UpsertProjectReferenceInput,
) -> Result<crate::v2_projects::UpsertProjectReferenceResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::upsert_project_reference_sync(&s, &slug, request)).await
}

#[tauri::command]
pub async fn delete_local_project_reference_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    ref_id: String,
) -> Result<crate::v2_projects::DeleteProjectReferenceResponse, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::delete_project_reference_sync(&s, &slug, &ref_id)).await
}

#[tauri::command]
pub async fn check_local_project_dependencies_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
) -> Result<vault_core::ProjectDependencyReport, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::check_project_dependencies_sync(&s, &slug)).await
}

#[tauri::command]
pub async fn pack_and_upload_project_v2(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_projects::PackUploadProjectRequest,
) -> Result<crate::v2_projects::PackUploadProjectResult, String> {
    let s = Arc::clone(state.inner());
    crate::v2_projects::pack_and_upload_project(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn preview_project_restore_v2(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_projects::ProjectRestoreRequest,
) -> Result<crate::v2_projects::ProjectRestorePreview, String> {
    let s = Arc::clone(state.inner());
    crate::v2_projects::preview_project_restore(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn apply_project_restore_v2(
    state: State<'_, Arc<AppState>>,
    request: crate::v2_projects::ProjectRestoreRequest,
) -> Result<crate::v2_projects::ProjectRestoreApplyResult, String> {
    let s = Arc::clone(state.inner());
    crate::v2_projects::apply_project_restore(s, request)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn compare_local_project_revisions_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    from_revision_no: u64,
    to_revision_no: u64,
) -> Result<vault_core::ProjectRevisionDiff, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        crate::v2_projects::compare_project_revisions_sync(
            &s,
            &slug,
            from_revision_no,
            to_revision_no,
        )
    })
    .await
}

#[tauri::command]
pub async fn create_local_project_ref_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    request: vault_core::CreateProjectRefInput,
) -> Result<vault_core::ProjectDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::create_project_ref_sync(&s, &slug, request)).await
}

#[tauri::command]
pub async fn delete_local_project_ref_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    kind: String,
    name: String,
) -> Result<vault_core::ProjectDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::delete_project_ref_sync(&s, &slug, &kind, &name)).await
}

#[tauri::command]
pub async fn switch_local_project_branch_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    branch_name: String,
) -> Result<vault_core::ProjectDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::switch_project_branch_sync(&s, &slug, &branch_name)).await
}

#[tauri::command]
pub async fn update_local_project_revision_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    revision_no: u64,
    request: vault_core::UpdateProjectRevisionInput,
) -> Result<vault_core::ProjectDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || {
        crate::v2_projects::update_project_revision_sync(&s, &slug, revision_no, request)
    })
    .await
}

#[tauri::command]
pub async fn rollback_local_project_revision_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    request: vault_core::RollbackProjectRevisionInput,
) -> Result<vault_core::ProjectDetail, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::rollback_project_revision_sync(&s, &slug, request)).await
}

#[tauri::command]
pub async fn prune_local_project_revisions_v2(
    state: State<'_, Arc<AppState>>,
    slug: String,
    request: vault_core::PruneProjectRevisionsInput,
) -> Result<vault_core::PruneProjectRevisionsResult, String> {
    let s = Arc::clone(state.inner());
    run_cmd(move || crate::v2_projects::prune_project_revisions_sync(&s, &slug, request)).await
}
