use crate::service::{ApiError, AppState};
use crate::sync_client::{apply_remote_auth, RemoteAuthHeaders};
use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use vault_core::{
    BindOrFetchInput, CommitSyncState, CompressionKind, CreateShelfInput, FileRole, OutboxRecord,
    PlanWorkspaceActionInput, RefKind, RemoteVerificationContext, ShelfRecord, SourceType,
    VaultEngine, Version, VersionFile, WorkspaceActionPlanResponse, WorkspaceCopyStatusResponse,
    WorkspaceRecord, WorkspaceRenameInput, WorkspaceSubmitInput,
};

// -----------------------------------------------------------------------------
// Workspace Write Boundary Gate (§3.4 #5 & §8.2)
// -----------------------------------------------------------------------------

pub fn is_workspace_write_enabled(runtime_mode: &str) -> bool {
    if let Ok(env_val) = std::env::var("MODEL_VAULT_WORKSPACE_WRITE") {
        let low = env_val.trim().to_ascii_lowercase();
        if matches!(low.as_str(), "0" | "false" | "no" | "off") {
            return false;
        }
        if matches!(low.as_str(), "1" | "true" | "yes" | "on") {
            return true;
        }
    }
    if std::path::Path::new("/.dockerenv").exists() {
        return false;
    }
    if runtime_mode.eq_ignore_ascii_case("nas") {
        return false;
    }
    cfg!(windows)
}

pub fn ensure_workspace_writable(runtime_mode: &str) -> Result<(), ApiError> {
    if !is_workspace_write_enabled(runtime_mode) {
        return Err(ApiError::workspace_read_only(
            "当前运行在只读 NAS / 网页服务端模式 (workspaceWrite=false)：禁止写入本机工作目录，浏览与历史下载仍可正常使用。",
        ));
    }
    Ok(())
}

// -----------------------------------------------------------------------------
// Frozen Workspace Plan Registry
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FrozenWorkspacePlan {
    pub core_plan: WorkspaceActionPlanResponse,
    pub dto: WorkspacePlanHttpResponse,
    pub expires_at: DateTime<Utc>,
}

#[derive(Default)]
pub struct WorkspacePlanRegistry {
    plans: Mutex<HashMap<String, FrozenWorkspacePlan>>,
}

impl WorkspacePlanRegistry {
    pub fn store(&self, plan: FrozenWorkspacePlan) {
        if let Ok(mut guard) = self.plans.lock() {
            let now = Utc::now();
            guard.retain(|_, v| v.expires_at > now);
            guard.insert(plan.core_plan.plan_id.clone(), plan);
        }
    }

    pub fn get(&self, plan_id: &str) -> Result<FrozenWorkspacePlan, ApiError> {
        let guard = self
            .plans
            .lock()
            .map_err(|_| ApiError::internal("Workspace plan mutex poisoned"))?;
        let found = guard
            .get(plan_id)
            .ok_or_else(|| ApiError::not_found(format!("Workspace plan not found: {plan_id}")))?;
        if found.expires_at <= Utc::now() {
            return Err(ApiError::bad_request(
                "Workspace plan expired; please re-run /api/v2/workspaces/:id/plan",
            ));
        }
        Ok(found.clone())
    }
}

// -----------------------------------------------------------------------------
// HTTP / Tauri DTOs (100% aligned with `src/types/models.ts` + `src/api/vaultApi.ts`!)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummaryDto {
    pub id: String,
    pub name: String,
    pub local_root: String,
    pub vault_id: String,
    pub copy_count: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileEntryDto {
    pub rel_path: String,
    pub role: FileRole,
    pub status: String,
    pub state: String,
    pub materialized_state: String,
    pub base_hash: Option<String>,
    pub observed_hash: Option<String>,
    pub base_size: u64,
    pub observed_size: u64,
    pub rename_from: Option<String>,
    pub locked: bool,
    pub selectable_for_commit: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkingCopyStatusDto {
    pub id: String,
    pub workspace_id: String,
    pub asset_id: String,
    pub asset_name: String,
    pub character_name: Option<String>,
    pub skin_name: Option<String>,
    pub branch_name: String,
    pub base_commit_id: Option<String>,
    pub base_version_label: Option<String>,
    pub last_remote_head: Option<String>,
    pub local_dir: String,
    pub managed: bool,
    pub status: String,
    pub visible_status: String,
    pub last_verified_at: Option<String>,
    pub files: Vec<WorkspaceFileEntryDto>,
    pub modified_count: u64,
    pub added_count: u64,
    pub missing_count: u64,
    pub untracked_count: u64,
    pub pending_outbox_count: u64,
    pub shelf_count: u64,
    pub local_bytes: u64,
    pub releasable_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfEntryDto {
    pub id: String,
    pub copy_id: String,
    pub asset_id: String,
    pub base_commit_id: Option<String>,
    pub branch_name: String,
    pub name: String,
    pub message: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub synced_to_nas: bool,
    pub files: Vec<vault_core::ShelfFileEntry>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceStatusHttpResponse {
    pub workspace: WorkspaceSummaryDto,
    pub copies: Vec<WorkingCopyStatusDto>,
    pub outbox: Vec<OutboxRecord>,
    pub shelves: Vec<ShelfEntryDto>,
    pub nas_reachable: bool,
    pub last_verified_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindOrFetchWorkspaceHttpRequest {
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    pub workspace_root: Option<String>,
    pub asset_id: String,
    pub branch_name: Option<String>,
    pub commit_id: Option<String>,
    pub local_dir: String,
    pub managed: Option<bool>,
    pub mode: Option<String>, // "bind" | "fetch"
    pub scope: Option<String>,
    pub include_paths: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BindOrFetchWorkspaceHttpResponse {
    pub workspace: WorkspaceSummaryDto,
    pub copy: WorkingCopyStatusDto,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceActionPlanHttpRequest {
    pub copy_id: Option<String>,
    pub action: String, // "fetch" | "switch" | "revert" | "release"
    pub target_branch: Option<String>,
    pub target_commit_id: Option<String>,
    pub selected_paths: Option<Vec<String>>,
    pub include_paths: Option<Vec<String>>,
    pub scope: Option<String>,
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePlanFileEntryDto {
    pub rel_path: String,
    pub role: FileRole,
    pub blake3_hash: Option<String>,
    pub raw_size: u64,
    pub action: String,
    pub eligible: bool,
    pub nas_verified: bool,
    pub referenced_by_other_copies: u64,
    pub skip_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePlanHttpResponse {
    pub plan_id: String,
    pub copy_id: String,
    pub action: String,
    pub managed: bool,
    pub nas_reachable: bool,
    pub nas_commit_verified: bool,
    pub base_commit_id: Option<String>,
    pub base_version_label: Option<String>,
    pub can_execute: bool,
    pub eligible_files: u64,
    pub skipped_files: u64,
    pub net_bytes_to_free: u64,
    pub estimated_download_bytes: u64,
    pub estimated_disk_bytes: u64,
    pub blocking_reasons: Vec<String>,
    pub warnings: Vec<String>,
    pub entries: Vec<WorkspacePlanFileEntryDto>,
    pub expires_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceApplyHttpRequest {
    pub plan_id: String,
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceApplyHttpResponse {
    pub plan_id: String,
    pub copy_id: String,
    pub action: String,
    pub applied_files: u64,
    pub skipped_files: u64,
    pub net_bytes_freed: u64,
    pub bytes_written: u64,
    pub new_base_commit_id: Option<String>,
    pub new_branch_name: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSubmitHttpRequest {
    pub copy_id: Option<String>,
    pub branch_name: Option<String>,
    #[serde(default)]
    pub message: String,
    pub version_label: Option<String>,
    #[serde(default)]
    pub selected_paths: Vec<String>,
    #[serde(default)]
    pub explicit_deletes: Vec<String>,
    #[serde(default)]
    pub deleted_paths: Vec<String>,
    #[serde(default)]
    pub renamed_paths: Vec<WorkspaceRenameInput>,
    #[serde(default)]
    pub is_release: bool,
    pub idempotency_key: Option<String>,
    #[serde(default = "default_true_ws")]
    pub push_to_nas: bool,
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
}

fn default_true_ws() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSubmitHttpResponse {
    pub commit_id: String,
    pub version_label: String,
    pub branch_name: String,
    pub outbox_id: String,
    pub outbox_status: String,
    pub total_files: u64,
    pub baseline_reused_count: u64,
    pub modified_committed_count: u64,
    pub uploaded_bytes: u64,
    pub idempotent_replay: bool,
    pub remaining_modified_count: u64,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateShelfHttpRequest {
    pub copy_id: Option<String>,
    pub name: String,
    pub message: Option<String>,
    pub selected_paths: Option<Vec<String>>,
    #[serde(default)]
    pub revert_after_shelf: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyShelfHttpRequest {
    #[serde(default)]
    pub drop_after_apply: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyShelfHttpResponse {
    pub applied_files: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxSyncHttpRequest {
    pub copy_id: Option<String>,
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxSyncHttpResponse {
    pub processed: u64,
    pub confirmed: u64,
    pub stopped_on_conflict: bool,
    pub failed: u64,
    pub uploaded_bytes: u64,
    pub outbox: Vec<OutboxRecord>,
}

// -----------------------------------------------------------------------------
// M3 Chunked Sync Prepare / Finalize DTOs (`POST /api/v2/sync/{prepare,finalize}`)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPrepareFileItem {
    pub rel_path: String,
    pub file_hash: String,
    pub raw_size: u64,
    #[serde(default)]
    pub chunk_hashes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPrepareRequest {
    pub asset_id: Option<String>,
    pub branch_name: Option<String>,
    pub expected_head_id: Option<String>,
    pub files: Vec<SyncPrepareFileItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPrepareResponse {
    pub protocol_version: u32,
    pub supported_layouts: Vec<String>,
    pub current_head_id: Option<String>,
    pub head_matches: bool,
    pub existing_files: Vec<String>,
    pub missing_files: Vec<String>,
    pub existing_chunks: Vec<String>,
    pub missing_chunks: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFinalizeChunkRef {
    pub ordinal: u32,
    pub offset: u64,
    pub chunk_hash: String,
    pub raw_size: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFinalizeFileItem {
    pub rel_path: String,
    pub role: FileRole,
    pub file_hash: String,
    pub raw_size: u64,
    #[serde(default)]
    pub mtime: i64,
    pub layout_kind: Option<String>, // "whole_blob" | "chunked"
    pub chunker_id: Option<String>,
    #[serde(default)]
    pub chunks: Vec<SyncFinalizeChunkRef>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFinalizeRequest {
    pub character_name: String,
    #[serde(default)]
    pub skin_name: String,
    #[serde(default)]
    pub variant_name: String,
    #[serde(default)]
    pub variant_work_dir: String,
    #[serde(default)]
    pub variant_tags: Vec<String>,
    pub asset_id: Option<String>,
    #[serde(default)]
    pub asset_kind: Option<String>,
    pub commit_id: String,
    #[serde(default)]
    pub parent_commit_ids: Vec<String>,
    #[serde(default = "default_main_br")]
    pub branch_name: String,
    pub expected_head_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub version_label: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub is_release: bool,
    #[serde(default)]
    pub pmx_stats: Option<vault_core::PmxQuickStats>,
    #[serde(default)]
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    pub files: Vec<SyncFinalizeFileItem>,
}

fn default_main_br() -> String {
    "main".to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFinalizeResponse {
    pub asset_id: String,
    pub commit_id: String,
    pub branch_name: String,
    pub idempotent_replay: bool,
    pub manifest_verified: bool,
    pub file_count: u64,
}

// -----------------------------------------------------------------------------
// Mapping Helpers
// -----------------------------------------------------------------------------

pub fn map_shelf_dto(s: ShelfRecord) -> ShelfEntryDto {
    let total_bytes: u64 = s.files.iter().map(|f| f.raw_size).sum();
    let file_count = s.files.len() as u64;
    ShelfEntryDto {
        id: s.id,
        copy_id: s.copy_id,
        asset_id: s.asset_id,
        base_commit_id: s.base_commit_id,
        branch_name: s.branch_name,
        name: s.name,
        message: s.message,
        file_count,
        total_bytes,
        synced_to_nas: s.synced_to_nas,
        files: s.files,
        created_at: s.created_at,
    }
}

pub fn map_copy_status_dto(
    engine: &VaultEngine,
    st: WorkspaceCopyStatusResponse,
) -> WorkingCopyStatusDto {
    let asset = engine.db().get_asset_record(&st.copy.asset_id).ok();
    let mut modified_count = 0u64;
    let mut added_count = 0u64;
    let mut missing_count = 0u64;
    let mut untracked_count = 0u64;

    let files: Vec<WorkspaceFileEntryDto> = st
        .files
        .into_iter()
        .map(|f| {
            match f.state.as_str() {
                "modified" => modified_count += 1,
                "added" => added_count += 1,
                "missing_confirm" => missing_count += 1,
                "untracked" => untracked_count += 1,
                _ => {}
            }
            let status_alias = if f.state == "unchanged" {
                "synced".to_string()
            } else {
                f.state.clone()
            };
            WorkspaceFileEntryDto {
                rel_path: f.rel_path,
                role: f.role,
                status: status_alias,
                state: f.state,
                materialized_state: f.materialized_state,
                base_hash: f.base_hash,
                observed_hash: f.observed_hash,
                base_size: f.base_size,
                observed_size: f.observed_size,
                rename_from: f.renamed_from,
                locked: false,
                selectable_for_commit: f.selectable_for_commit,
            }
        })
        .collect();

    WorkingCopyStatusDto {
        id: st.copy.id,
        workspace_id: st.copy.workspace_id,
        asset_id: st.copy.asset_id,
        asset_name: st.copy.asset_name,
        character_name: asset.as_ref().and_then(|a| a.character_name.clone()),
        skin_name: asset.as_ref().and_then(|a| a.skin_name.clone()),
        branch_name: st.copy.branch_name,
        base_commit_id: st.copy.base_commit_id,
        base_version_label: st.copy.base_version_label,
        last_remote_head: st.remote_head_id.or(st.copy.last_remote_head),
        local_dir: st.copy.local_dir,
        managed: st.copy.managed,
        status: st.visible_status.clone(),
        visible_status: st.visible_status,
        last_verified_at: st.copy.last_verified_at,
        files,
        modified_count,
        added_count,
        missing_count,
        untracked_count,
        pending_outbox_count: st.pending_outbox_count,
        shelf_count: st.shelf_count,
        local_bytes: st.local_disk_bytes,
        releasable_bytes: st.releasable_bytes,
    }
}

pub fn build_workspace_summary_dto(
    ws: WorkspaceRecord,
    copy_count: u64,
) -> WorkspaceSummaryDto {
    WorkspaceSummaryDto {
        id: ws.id,
        name: ws.name,
        local_root: ws.local_root,
        vault_id: ws.vault_id,
        copy_count,
        created_at: ws.created_at,
        updated_at: ws.updated_at,
    }
}

pub fn map_workspace_plan_dto(
    engine: &VaultEngine,
    plan: &WorkspaceActionPlanResponse,
    remote_ctx: &RemoteVerificationContext,
) -> Result<WorkspacePlanHttpResponse, ApiError> {
    let copy = engine.db().get_working_copy(&plan.copy_id)?;
    let mut entries = Vec::with_capacity(plan.items.len() + plan.skipped.len());
    for item in &plan.items {
        entries.push(WorkspacePlanFileEntryDto {
            rel_path: item.rel_path.clone(),
            role: FileRole::classify_path(std::path::Path::new(&item.rel_path)),
            blake3_hash: item.blake3_hash.clone(),
            raw_size: item.raw_size,
            action: item.action.clone(),
            eligible: true,
            nas_verified: item.nas_verified,
            referenced_by_other_copies: 0,
            skip_reason: None,
        });
    }
    for item in &plan.skipped {
        entries.push(WorkspacePlanFileEntryDto {
            rel_path: item.rel_path.clone(),
            role: FileRole::classify_path(std::path::Path::new(&item.rel_path)),
            blake3_hash: item.blake3_hash.clone(),
            raw_size: item.raw_size,
            action: item.action.clone(),
            eligible: false,
            nas_verified: item.nas_verified,
            referenced_by_other_copies: 0,
            skip_reason: item.reason.clone(),
        });
    }
    Ok(WorkspacePlanHttpResponse {
        plan_id: plan.plan_id.clone(),
        copy_id: plan.copy_id.clone(),
        action: plan.action.clone(),
        managed: copy.managed,
        nas_reachable: !remote_ctx.remote_configured || remote_ctx.remote_reachable,
        nas_commit_verified: remote_ctx.nas_base_commit_verified,
        base_commit_id: copy.base_commit_id,
        base_version_label: copy.base_version_label,
        can_execute: plan.can_execute,
        eligible_files: plan.items.len() as u64,
        skipped_files: plan.skipped.len() as u64,
        net_bytes_to_free: plan.net_free_bytes,
        estimated_download_bytes: plan.bytes_to_write,
        estimated_disk_bytes: plan.bytes_to_write,
        blocking_reasons: plan.blocked_reasons.clone(),
        warnings: plan.warnings.clone(),
        entries,
        expires_at: plan.expires_at.clone(),
    })
}

// -----------------------------------------------------------------------------
// Async Remote NAS Verification & Outbox Sync Helpers
// -----------------------------------------------------------------------------

fn build_http_client() -> Result<Client, ApiError> {
    Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| ApiError::internal(format!("HTTP client error: {e}")))
}

fn apply_token(
    req: reqwest::RequestBuilder,
    auth: &RemoteAuthHeaders,
) -> reqwest::RequestBuilder {
    apply_remote_auth(req, auth)
}

/// Probes remote NAS to determine reachability, current remote branch head, and whether the exact
/// `base_commit_id` is 100% independently recoverable on NAS (manifest `allAvailableInVault == true`
/// AND retained by a branch/tag ref on NAS!).
pub async fn probe_remote_verification_context(
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    asset_id: &str,
    branch_name: &str,
    base_commit_id: Option<&str>,
) -> RemoteVerificationContext {
    let base_url = remote_url.trim().trim_end_matches('/');
    if base_url.is_empty() {
        return RemoteVerificationContext {
            remote_configured: false,
            remote_reachable: false,
            remote_head_id: None,
            nas_base_commit_verified: false,
            nas_verify_error: Some(
                "尚未配置远端 NAS 地址 (remoteVaultUrl)，无法核验 NAS 独立恢复能力".to_string(),
            ),
        };
    }

    let Ok(client) = build_http_client() else {
        return RemoteVerificationContext {
            remote_configured: true,
            remote_reachable: false,
            remote_head_id: None,
            nas_base_commit_verified: false,
            nas_verify_error: Some("无法初始化 HTTP 客户端".to_string()),
        };
    };

    // 1. Probe health
    let health_res = apply_token(
        client.get(format!("{base_url}/api/health")),
        auth,
    )
    .send()
    .await;
    let reachable = match health_res {
        Ok(r) if r.status().is_success() => true,
        _ => {
            return RemoteVerificationContext {
                remote_configured: true,
                remote_reachable: false,
                remote_head_id: None,
                nas_base_commit_verified: false,
                nas_verify_error: Some(format!("远端 NAS ({base_url}) 当前不可达")),
            };
        }
    };

    // 2. Query remote asset graph for current branch head & retained refs
    let mut remote_head_id = None;
    let mut commit_retained_on_nas = false;
    if let Ok(resp) = apply_token(
        client.get(format!("{base_url}/api/v2/assets/{asset_id}/graph")),
        auth,
    )
    .send()
    .await
    {
        if resp.status().is_success() {
            if let Ok(val) = resp.json::<Value>().await {
                if let Some(refs) = val.get("refs").and_then(|v| v.as_array()) {
                    for r in refs {
                        let kind = r.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                        let name = r.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let target = r.get("targetVersionId").and_then(|v| v.as_str());
                        if kind == "branch" && name == branch_name {
                            remote_head_id = target.map(ToOwned::to_owned);
                        }
                        if let (Some(t), Some(bc)) = (target, base_commit_id) {
                            if t == bc {
                                commit_retained_on_nas = true;
                            }
                        }
                    }
                }
                if !commit_retained_on_nas {
                    if let (Some(commits), Some(bc)) =
                        (val.get("commits").and_then(|v| v.as_array()), base_commit_id)
                    {
                        if commits
                            .iter()
                            .any(|c| c.get("id").and_then(|v| v.as_str()) == Some(bc))
                        {
                            // Commit exists in remote asset history DAG
                            commit_retained_on_nas = true;
                        }
                    }
                }
            }
        }
    }

    // 3. Verify exact `base_commit_id` manifest on NAS (`allAvailableInVault == true`)!
    let (verified, verify_err) = match base_commit_id {
        None => (false, Some("当前副本无基线提交".to_string())),
        Some(cid) => {
            match apply_token(
                client.get(format!("{base_url}/api/v2/commits/{cid}/manifest")),
                auth,
            )
            .send()
            .await
            {
                Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                    Ok(val) => {
                        let all_avail = val
                            .get("allAvailableInVault")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let file_cnt = val.get("fileCount").and_then(|v| v.as_u64()).unwrap_or(0);
                        if all_avail && file_cnt > 0 && commit_retained_on_nas {
                            (true, None)
                        } else if !all_avail {
                            (
                                false,
                                Some(format!("NAS 端提交 {cid} 存在缺失归档对象/数据块")),
                            )
                        } else if !commit_retained_on_nas {
                            (
                                false,
                                Some(format!("NAS 端提交 {cid} 未被有效分支或标签保留")),
                            )
                        } else {
                            (false, Some("NAS 端提交文件清单为空".to_string()))
                        }
                    }
                    Err(e) => (false, Some(format!("解析 NAS 清单失败: {e}"))),
                },
                Ok(resp) => (
                    false,
                    Some(format!(
                        "NAS 端未找到精确基线提交 {cid} (HTTP {})",
                        resp.status().as_u16()
                    )),
                ),
                Err(e) => (false, Some(format!("校验 NAS 清单失败: {e}"))),
            }
        }
    };

    RemoteVerificationContext {
        remote_configured: true,
        remote_reachable: reachable,
        remote_head_id,
        nas_base_commit_verified: verified,
        nas_verify_error: verify_err,
    }
}

/// Probes remote NAS reachability and per-copy `RemoteVerificationContext` for every working copy
/// belonging to a workspace (or the owning workspace of a copy ID).
/// Returns `(remote_configured, remote_reachable, per_copy_contexts)`.
pub async fn probe_workspace_remote_contexts(
    state: &Arc<AppState>,
    ws_or_copy_id: &str,
    remote_url_override: Option<&str>,
    api_token_override: Option<&str>,
) -> (bool, bool, HashMap<String, RemoteVerificationContext>) {
    let s = Arc::clone(state);
    let id_owned = ws_or_copy_id.to_string();
    let meta = tokio::task::spawn_blocking(move || {
        let settings = s.get_settings()?;
        let copies = s.resolve_workspace_copies_meta(&id_owned).unwrap_or_default();
        Ok::<_, ApiError>((settings, copies))
    })
    .await
    .ok()
    .and_then(|r| r.ok());

    let Some((settings, copies)) = meta else {
        return (false, true, HashMap::new());
    };

    let remote_url = remote_url_override
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .unwrap_or(&settings.remote_vault_url)
        .trim()
        .trim_end_matches('/');
    let (_, _, mirror_cf_id, mirror_cf_secret) =
        crate::v2_mirror::load_mirror_remote_auth(state);
    let mut auth =
        RemoteAuthHeaders::from_settings(&settings, api_token_override, None, None);
    if auth.cf_access_client_id.is_none() {
        auth.cf_access_client_id = mirror_cf_id;
    }
    if auth.cf_access_client_secret.is_none() {
        auth.cf_access_client_secret = mirror_cf_secret;
    }

    if remote_url.is_empty() {
        return (false, true, HashMap::new());
    }

    // Probe `/api/health` first so `nasReachable` is accurate even when the workspace has 0 copies!
    let reachable = match build_http_client() {
        Ok(client) => match apply_token(
            client.get(format!("{remote_url}/api/health")),
            &auth,
        )
        .send()
        .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        },
        Err(_) => false,
    };

    let mut per_copy = HashMap::with_capacity(copies.len());
    if !reachable {
        for wc in copies {
            per_copy.insert(
                wc.id,
                RemoteVerificationContext {
                    remote_configured: true,
                    remote_reachable: false,
                    remote_head_id: None,
                    nas_base_commit_verified: false,
                    nas_verify_error: Some(format!("远端 NAS ({remote_url}) 当前不可达")),
                },
            );
        }
        return (true, false, per_copy);
    }

    for wc in copies {
        let ctx = probe_remote_verification_context(
            remote_url,
            &auth,
            &wc.asset_id,
            &wc.branch_name,
            wc.base_commit_id.as_deref(),
        )
        .await;
        per_copy.insert(wc.id, ctx);
    }

    (true, true, per_copy)
}

/// Drains pending outbox commits for a working copy OR across all working copies of a workspace
/// in strict parent-commit order to remote NAS using `/api/v2/sync/prepare`, `/api/v2/chunks/:hash`
/// (or `/api/blobs/:hash`), and `/api/v2/sync/finalize`.
/// Stops immediately on `409 HEAD_MOVED`, marking the entry `conflict` while preserving all later outbox entries!
pub async fn drain_outbox_to_remote(
    state: Arc<AppState>,
    copy_id_or_ws: String,
    remote_url_override: Option<String>,
    api_token_override: Option<String>,
) -> Result<OutboxSyncHttpResponse, ApiError> {
    let (remote_url, auth, copy_ids) = {
        let settings = state.get_settings()?;
        let url = remote_url_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&settings.remote_vault_url)
            .trim()
            .trim_end_matches('/')
            .to_string();
        let auth = RemoteAuthHeaders::from_state_with_overrides(
            &state,
            api_token_override.as_deref(),
            None,
            None,
        )?;
        let cids = state.list_copy_ids_for_outbox(&copy_id_or_ws)?;
        (url, auth, cids)
    };

    if remote_url.is_empty() {
        let mut all_ob = Vec::new();
        for cid in &copy_ids {
            if let Ok((_, obs)) = state.get_copy_and_outbox(cid) {
                all_ob.extend(obs);
            }
        }
        return Ok(OutboxSyncHttpResponse {
            processed: 0,
            confirmed: 0,
            stopped_on_conflict: false,
            failed: 0,
            uploaded_bytes: 0,
            outbox: all_ob,
        });
    }

    let client = build_http_client()?;
    let mut processed = 0u64;
    let mut confirmed = 0u64;
    let mut failed = 0u64;
    let mut stopped_on_conflict = false;
    let mut uploaded_bytes = 0u64;

    for copy_id in &copy_ids {
        let (_, copy_ob) = state.get_copy_and_outbox(copy_id)?;
        let pending_items = sort_outbox_topologically(
            copy_ob
                .into_iter()
                .filter(|o| o.status == "pending" || o.status == "failed" || o.status == "pushing")
                .collect(),
        );

        for ob in pending_items {
            processed += 1;
            state.update_outbox_entry(&ob.id, "pushing", None, None, true)?;

            // Gather local commit, files, layouts & chunk metadata
            let bundle = state.build_v2_sync_bundle(
                &ob.commit_id,
                &ob.branch_name,
                ob.expected_head_id.clone(),
                Some(ob.idempotency_key.clone()),
            )?;

            // 1. Prepare on remote NAS
            let prep_req = serde_json::json!({
                "assetId": bundle.asset_id,
                "branchName": ob.branch_name,
                "expectedHeadId": ob.expected_head_id,
                "files": bundle.prepare_files,
            });
            let prep_resp = match apply_token(
                client.post(format!("{remote_url}/api/v2/sync/prepare")),
                &auth,
            )
            .json(&prep_req)
            .send()
            .await
            {
                Ok(r) => r,
                Err(e) => {
                    let _ = state.update_outbox_entry(
                        &ob.id,
                        "pending",
                        Some("OFFLINE"),
                        Some(&format!("NAS 不可达: {e}")),
                        false,
                    );
                    failed += 1;
                    break;
                }
            };

            if !prep_resp.status().is_success() {
                let status_code = prep_resp.status().as_u16();
                let text = prep_resp.text().await.unwrap_or_default();
                let _ = state.update_outbox_entry(
                    &ob.id,
                    "failed",
                    Some(&format!("HTTP_{status_code}")),
                    Some(&text),
                    false,
                );
                failed += 1;
                break;
            }

            let prep_val: Value = prep_resp
                .json()
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?;

            let missing_chunks: HashSet<String> = prep_val
                .get("missingChunks")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let missing_files: HashSet<String> = prep_val
                .get("missingFiles")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();

            let missing_whole_files: Vec<String> = missing_files
                .iter()
                .filter(|fhash| !bundle.chunked_file_hashes.contains(*fhash))
                .cloned()
                .collect();
            let total_upload_items = (missing_chunks.len() + missing_whole_files.len()) as u64;

            struct OutboxUploadTaskGuard {
                transfers: Arc<crate::transfer_telemetry::TransferTelemetryHub>,
                id: String,
                active: bool,
            }
            impl OutboxUploadTaskGuard {
                fn finish(&mut self, status: &str, message: impl Into<String>) {
                    if self.active {
                        self.active = false;
                        self.transfers.finish_task(&self.id, status, message);
                    }
                }
            }
            impl Drop for OutboxUploadTaskGuard {
                fn drop(&mut self) {
                    if self.active {
                        self.transfers
                            .finish_task(&self.id, "failed", "同步工作区提交中断或失败");
                    }
                }
            }

            let mut upload_task_guard = OutboxUploadTaskGuard {
                transfers: Arc::clone(&state.transfers),
                id: format!("outbox-push-{}", uuid::Uuid::new_v4()),
                active: false,
            };
            let mut est_chunk_sizes: HashMap<String, u64> = HashMap::new();
            let mut est_file_sizes: HashMap<String, u64> = HashMap::new();
            if total_upload_items > 0 {
                let mut est_total_bytes = 0u64;
                for chash in &missing_chunks {
                    let sz = bundle
                        .chunk_raw_sizes
                        .get(&chash.to_ascii_lowercase())
                        .copied()
                        .unwrap_or(0);
                    est_chunk_sizes.insert(chash.clone(), sz);
                    est_total_bytes = est_total_bytes.saturating_add(sz);
                }
                for fhash in &missing_whole_files {
                    let sz = bundle
                        .file_raw_sizes
                        .get(&fhash.to_ascii_lowercase())
                        .copied()
                        .unwrap_or(0);
                    est_file_sizes.insert(fhash.clone(), sz);
                    est_total_bytes = est_total_bytes.saturating_add(sz);
                }
                state.transfers.start_task(
                    &upload_task_guard.id,
                    "outbox_push",
                    "同步工作区提交 → NAS",
                    "upload",
                    Some(est_total_bytes),
                    Some(total_upload_items),
                    None,
                    false,
                );
                upload_task_guard.active = true;
            }
            let mut completed_upload_items = 0u64;

            // 2. Upload missing chunks via PUT /api/v2/chunks/:hash
            let mut upload_failed = false;
            for chash in &missing_chunks {
                let st_read = Arc::clone(&state);
                let chash_read = chash.clone();
                let raw_chunk =
                    tokio::task::spawn_blocking(move || st_read.read_chunk_raw_v2(&chash_read))
                        .await
                        .map_err(|e| ApiError::internal(format!("Chunk read join error: {e}")))??;
                let len = raw_chunk.len() as u64;
                let est = est_chunk_sizes.get(chash).copied().unwrap_or(0);
                if upload_task_guard.active && len != est {
                    state.transfers.adjust_task_total_bytes(
                        &upload_task_guard.id,
                        crate::transfer_telemetry::wire_size_delta(len, est),
                    );
                }
                let task_id_opt = upload_task_guard
                    .active
                    .then(|| upload_task_guard.id.clone());
                match crate::transfer_telemetry::with_counting_upload_body(
                    apply_token(
                        client.put(format!("{remote_url}/api/v2/chunks/{chash}")),
                        &auth,
                    ),
                    raw_chunk,
                    Arc::clone(&state.transfers),
                    task_id_opt,
                )
                .send()
                .await
                {
                    Ok(r) if r.status().is_success() => {
                        uploaded_bytes += len;
                        completed_upload_items += 1;
                        if upload_task_guard.active {
                            state.transfers.update_task(
                                &upload_task_guard.id,
                                Some("uploading"),
                                Some(&format!(
                                    "上传分块 {completed_upload_items}/{total_upload_items}"
                                )),
                                Some(completed_upload_items as f64 / total_upload_items as f64),
                                None,
                                None,
                                Some(completed_upload_items),
                                Some(Some(total_upload_items)),
                            );
                        }
                    }
                    Ok(r) => {
                        let msg =
                            format!("Upload chunk {chash} failed: HTTP {}", r.status().as_u16());
                        let _ = state.update_outbox_entry(
                            &ob.id,
                            "failed",
                            Some("CHUNK_UPLOAD_FAILED"),
                            Some(&msg),
                            false,
                        );
                        upload_task_guard.finish("failed", &msg);
                        upload_failed = true;
                        break;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        let _ = state.update_outbox_entry(
                            &ob.id,
                            "pending",
                            Some("OFFLINE"),
                            Some(&msg),
                            false,
                        );
                        upload_task_guard.finish("failed", &msg);
                        upload_failed = true;
                        break;
                    }
                }
            }
            if upload_failed {
                failed += 1;
                break;
            }

            // 3. Upload missing whole-blob files via PUT /api/blobs/:hash
            for fhash in &missing_whole_files {
                let st_read = Arc::clone(&state);
                let fhash_read = fhash.clone();
                let raw_bytes = tokio::task::spawn_blocking(move || {
                    st_read.read_archived_file_bytes_v2(&fhash_read)
                })
                .await
                .map_err(|e| ApiError::internal(format!("Archived file read join error: {e}")))??;
                let len = raw_bytes.len() as u64;
                let est = est_file_sizes.get(fhash).copied().unwrap_or(0);
                if upload_task_guard.active && len != est {
                    state.transfers.adjust_task_total_bytes(
                        &upload_task_guard.id,
                        crate::transfer_telemetry::wire_size_delta(len, est),
                    );
                }
                let task_id_opt = upload_task_guard
                    .active
                    .then(|| upload_task_guard.id.clone());
                match crate::transfer_telemetry::with_counting_upload_body(
                    apply_token(
                        client.put(format!("{remote_url}/api/blobs/{fhash}")),
                        &auth,
                    ),
                    raw_bytes,
                    Arc::clone(&state.transfers),
                    task_id_opt,
                )
                .send()
                .await
                {
                    Ok(r) if r.status().is_success() => {
                        uploaded_bytes += len;
                        completed_upload_items += 1;
                        if upload_task_guard.active {
                            state.transfers.update_task(
                                &upload_task_guard.id,
                                Some("uploading"),
                                Some(&format!(
                                    "上传文件 {completed_upload_items}/{total_upload_items}"
                                )),
                                Some(completed_upload_items as f64 / total_upload_items as f64),
                                None,
                                None,
                                Some(completed_upload_items),
                                Some(Some(total_upload_items)),
                            );
                        }
                    }
                    Ok(r) => {
                        let msg =
                            format!("Upload blob {fhash} failed: HTTP {}", r.status().as_u16());
                        let _ = state.update_outbox_entry(
                            &ob.id,
                            "failed",
                            Some("BLOB_UPLOAD_FAILED"),
                            Some(&msg),
                            false,
                        );
                        upload_task_guard.finish("failed", &msg);
                        upload_failed = true;
                        break;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        let _ = state.update_outbox_entry(
                            &ob.id,
                            "pending",
                            Some("OFFLINE"),
                            Some(&msg),
                            false,
                        );
                        upload_task_guard.finish("failed", &msg);
                        upload_failed = true;
                        break;
                    }
                }
            }
            if upload_failed {
                failed += 1;
                break;
            }

            // 4. Finalize commit atomically on NAS with expectedHeadId & idempotencyKey!
            let fin_resp = match apply_token(
                client.post(format!("{remote_url}/api/v2/sync/finalize")),
                &auth,
            )
            .json(&bundle.finalize_payload)
            .send()
            .await
            {
                Ok(r) => r,
                Err(e) => {
                    let msg = e.to_string();
                    let _ = state.update_outbox_entry(
                        &ob.id,
                        "pending",
                        Some("OFFLINE"),
                        Some(&msg),
                        false,
                    );
                    upload_task_guard.finish("failed", &msg);
                    failed += 1;
                    break;
                }
            };

            if fin_resp.status().is_success() {
                state.update_outbox_entry(&ob.id, "confirmed", None, None, false)?;
                state.mark_copy_remote_head(copy_id, Some(&ob.commit_id))?;
                upload_task_guard.finish(
                    "succeeded",
                    format!("已同步 {completed_upload_items} 项至 NAS"),
                );
                confirmed += 1;
            } else if fin_resp.status().as_u16() == 409 {
                let body_text = fin_resp.text().await.unwrap_or_default();
                let err_val: Value =
                    serde_json::from_str(&body_text).unwrap_or_else(|_| serde_json::json!({}));
                let code = err_val
                    .get("errorCode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("HEAD_MOVED");
                let msg = err_val
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&body_text);
                state.update_outbox_entry(&ob.id, "conflict", Some(code), Some(msg), false)?;
                upload_task_guard.finish("failed", msg);
                stopped_on_conflict = true;
                break;
            } else {
                let code = format!("HTTP_{}", fin_resp.status().as_u16());
                let body_text = fin_resp.text().await.unwrap_or_default();
                state.update_outbox_entry(&ob.id, "failed", Some(&code), Some(&body_text), false)?;
                upload_task_guard.finish("failed", &body_text);
                failed += 1;
                break;
            }
        }
    }

    let mut updated_ob = Vec::new();
    for cid in &copy_ids {
        if let Ok((_, obs)) = state.get_copy_and_outbox(cid) {
            updated_ob.extend(obs);
        }
    }
    Ok(OutboxSyncHttpResponse {
        processed,
        confirmed,
        stopped_on_conflict,
        failed,
        uploaded_bytes,
        outbox: updated_ob,
    })
}

fn sort_outbox_topologically(items: Vec<OutboxRecord>) -> Vec<OutboxRecord> {
    let commit_ids: HashSet<String> = items.iter().map(|o| o.commit_id.clone()).collect();
    let mut remaining = items;
    let mut ordered = Vec::with_capacity(remaining.len());
    let mut emitted: HashSet<String> = HashSet::new();

    while !remaining.is_empty() {
        let mut progressed = false;
        let mut next_rem = Vec::new();
        for item in remaining {
            let parent_in_queue = item
                .parent_commit_id
                .as_ref()
                .map(|p| commit_ids.contains(p) && !emitted.contains(p))
                .unwrap_or(false);
            if !parent_in_queue {
                emitted.insert(item.commit_id.clone());
                ordered.push(item);
                progressed = true;
            } else {
                next_rem.push(item);
            }
        }
        if !progressed {
            // Cycle/fallback: preserve creation order
            ordered.extend(next_rem);
            break;
        }
        remaining = next_rem;
    }
    ordered
}

// -----------------------------------------------------------------------------
// Server-Side M3 Sync Prepare & Finalize Execution
// -----------------------------------------------------------------------------

/// DB-only snapshot collected under a brief lock for `sync_prepare_v2`.
pub struct SyncPrepareDbSnapshot {
    pub current_head_id: Option<String>,
    /// Maps normalized `file_hash` -> `Some(chunk_hashes)` if DB records a chunked layout, or `None` for whole_blob.
    pub db_chunked_layouts: HashMap<String, Vec<String>>,
    /// Chunks already registered in SQLite `chunks` table (avoids unnecessary DB recovery).
    pub db_known_chunks: HashSet<String>,
}

/// Phase 1 of lock-free `sync_prepare`: pure SQLite queries (0 disk I/O).
pub fn collect_sync_prepare_db_snapshot(
    engine: &VaultEngine,
    req: &SyncPrepareRequest,
) -> Result<SyncPrepareDbSnapshot, ApiError> {
    let mut current_head_id = None;
    if let Some(ref aid) = req.asset_id {
        if let Ok((resolved_aid, _)) = engine.db().resolve_asset_ids(aid) {
            let br = req.branch_name.as_deref().unwrap_or("main");
            current_head_id = engine
                .db()
                .get_ref(&resolved_aid, RefKind::Branch, br)?
                .map(|r| r.target_version_id);
        }
    }

    let mut db_chunked_layouts = HashMap::new();
    let mut db_known_chunks = HashSet::new();
    let mut seen_f = HashSet::new();
    let mut seen_c = HashSet::new();

    for f in &req.files {
        let fh = f.file_hash.trim().to_ascii_lowercase();
        if !fh.is_empty() && seen_f.insert(fh.clone()) {
            if let Some(layout) = engine.db().get_file_layout(&fh)? {
                if layout.layout_kind == vault_core::LayoutKind::Chunked {
                    let chunks = engine.db().list_file_chunks(&fh)?;
                    db_chunked_layouts.insert(
                        fh,
                        chunks.into_iter().map(|c| c.chunk_hash).collect(),
                    );
                }
            }
        }
        for ch in &f.chunk_hashes {
            let ch_norm = ch.trim().to_ascii_lowercase();
            if !ch_norm.is_empty() && seen_c.insert(ch_norm.clone()) {
                if engine.db().get_chunk(&ch_norm)?.is_some() {
                    db_known_chunks.insert(ch_norm);
                }
            }
        }
    }

    Ok(SyncPrepareDbSnapshot {
        current_head_id,
        db_chunked_layouts,
        db_known_chunks,
    })
}

/// Phase 2 of lock-free `sync_prepare`: all disk `stat`/existence probes run WITHOUT `VaultEngine` lock.
/// Also returns any on-disk orphan chunks missing from SQLite so caller can register them in a tiny lock.
pub fn execute_sync_prepare_disk_checks(
    cas: &vault_core::CasStore,
    req: &SyncPrepareRequest,
    snap: SyncPrepareDbSnapshot,
) -> Result<(SyncPrepareResponse, Vec<(String, u64, u64, CompressionKind)>), ApiError> {
    let head_matches = match &req.expected_head_id {
        Some(exp) if !exp.trim().is_empty() => snap.current_head_id.as_deref() == Some(exp.trim()),
        Some(_) => snap.current_head_id.is_none(),
        None => true,
    };

    let mut existing_files = Vec::new();
    let mut missing_files = Vec::new();
    let mut seen_f = HashSet::new();

    for f in &req.files {
        let fh = f.file_hash.trim().to_ascii_lowercase();
        if fh.is_empty() || !seen_f.insert(fh.clone()) {
            continue;
        }
        let available = if let Some(chunk_hashes) = snap.db_chunked_layouts.get(&fh) {
            let mut all_ok = true;
            for ch in chunk_hashes {
                if cas.locate_existing_chunk(ch)?.is_none() {
                    all_ok = false;
                    break;
                }
            }
            all_ok
        } else {
            cas.locate_existing_blob(&fh)?.is_some()
        };

        if available {
            existing_files.push(fh);
        } else {
            missing_files.push(fh);
        }
    }

    let mut existing_chunks = Vec::new();
    let mut missing_chunks = Vec::new();
    let mut orphan_chunks_to_register = Vec::new();
    let mut seen_c = HashSet::new();

    for f in &req.files {
        for raw_ch in &f.chunk_hashes {
            let ch = raw_ch.trim().to_ascii_lowercase();
            if ch.is_empty() || !seen_c.insert(ch.clone()) {
                continue;
            }
            if let Some((_path, codec, stored_size)) = cas.locate_existing_chunk(&ch)? {
                if !snap.db_known_chunks.contains(&ch) {
                    let raw_size = cas
                        .read_chunk_bytes_verified(&ch, Some(codec))
                        .map(|b| b.len() as u64)
                        .unwrap_or(stored_size);
                    orphan_chunks_to_register.push((ch.clone(), raw_size, stored_size, codec));
                }
                existing_chunks.push(ch);
            } else {
                missing_chunks.push(ch);
            }
        }
    }

    let resp = SyncPrepareResponse {
        protocol_version: 2,
        supported_layouts: vec!["whole_blob".to_string(), "chunked".to_string()],
        current_head_id: snap.current_head_id,
        head_matches,
        existing_files,
        missing_files,
        existing_chunks,
        missing_chunks,
    };
    Ok((resp, orphan_chunks_to_register))
}

pub fn handle_sync_prepare_core(
    engine: &VaultEngine,
    req: SyncPrepareRequest,
) -> Result<SyncPrepareResponse, ApiError> {
    let snap = collect_sync_prepare_db_snapshot(engine, &req)?;
    let (resp, orphans) = execute_sync_prepare_disk_checks(engine.cas(), &req, snap)?;
    for (ch, raw_size, stored_size, codec) in orphans {
        let _ = engine
            .db()
            .ensure_chunk_present(&ch, raw_size, stored_size, codec);
    }
    Ok(resp)
}

/// Lock-free pre-verified file record for `sync_finalize_v2`.
pub enum PreverifiedSyncFile {
    Chunked {
        file_hash: String,
        raw_size: u64,
        chunker_id: String,
        layout_rows: Vec<(u32, u64, String, u64, u64, CompressionKind)>,
    },
    WholeBlob {
        file_hash: String,
        raw_size: u64,
        compression: CompressionKind,
        stored_size: u64,
    },
    /// Whole-blob file was not found in `objects/`; check in DB whether it already exists as a chunked layout.
    NeedsDbAvailabilityCheck {
        file_hash: String,
        rel_path: String,
    },
}

const ALLOWED_ASSET_KINDS: &[&str] = &[
    "model",
    "part",
    "assembly",
    "outfit",
    "scene",
    "media",
    "reference",
    "audio",
];

const SELF_HEALABLE_ASSET_KINDS: &[&str] = &[
    "part",
    "assembly",
    "outfit",
    "scene",
    "media",
    "reference",
    "audio",
];

fn apply_synced_asset_kind(
    engine: &VaultEngine,
    asset_id: &str,
    requested_kind: Option<&str>,
) {
    let Some(clean_k) = requested_kind
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    if !ALLOWED_ASSET_KINDS.contains(&clean_k.as_str()) {
        return;
    }
    if let Ok(asset) = engine.db().get_asset_record(asset_id) {
        if clean_k != "model" || asset.kind == "model" {
            let _ = engine.db().set_asset_kind(asset_id, &clean_k);
        }
    }
}

fn maybe_self_heal_asset_kind(
    engine: &VaultEngine,
    asset_id: &str,
    requested_kind: Option<&str>,
) {
    let Some(clean_k) = requested_kind
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    if !SELF_HEALABLE_ASSET_KINDS.contains(&clean_k.as_str()) {
        return;
    }
    if let Ok(asset) = engine.db().get_asset_record(asset_id) {
        if asset.kind == "model" {
            let _ = engine.db().set_asset_kind(asset_id, &clean_k);
        }
    }
}

/// Fast read-only idempotency check before running expensive disk verification on `sync_finalize`.
pub fn check_sync_finalize_idempotent(
    engine: &VaultEngine,
    req: &SyncFinalizeRequest,
) -> Result<Option<SyncFinalizeResponse>, ApiError> {
    if req.commit_id.trim().is_empty() {
        return Err(ApiError::bad_request("commitId cannot be empty"));
    }
    if let Some(ref aid) = req.asset_id {
        if let Ok((resolved_aid, _)) = engine.db().resolve_asset_ids(aid) {
            if let Some(ref key) = req.idempotency_key {
                let clean = key.trim();
                if !clean.is_empty() {
                    if let Some(existing_vid) =
                        engine.db().get_idempotent_commit(clean, &resolved_aid)?
                    {
                        if let Ok(existing_ver) = engine.db().get_version(&existing_vid) {
                            if existing_ver.sync_state != CommitSyncState::Complete {
                                // Incomplete placeholder / uploading / remote_stub MUST promote, not short-circuit.
                                return Ok(None);
                            }
                        }
                        maybe_self_heal_asset_kind(
                            engine,
                            &resolved_aid,
                            req.asset_kind.as_deref(),
                        );
                        let existing_files = engine.db().list_version_files(&existing_vid)?;
                        return Ok(Some(SyncFinalizeResponse {
                            asset_id: resolved_aid,
                            commit_id: existing_vid,
                            branch_name: req.branch_name.clone(),
                            idempotent_replay: true,
                            manifest_verified: true,
                            file_count: existing_files.len() as u64,
                        }));
                    }
                }
            }
        }
    }
    if let Ok(existing_ver) = engine.db().get_version(&req.commit_id) {
        if existing_ver.sync_state != CommitSyncState::Complete {
            // Incomplete placeholder / uploading / remote_stub MUST promote, not short-circuit.
            return Ok(None);
        }
        let asset_id = engine
            .db()
            .resolve_asset_ids(&existing_ver.variant_id)
            .map(|(a, _)| a)
            .unwrap_or_else(|_| req.asset_id.clone().unwrap_or_default());
        maybe_self_heal_asset_kind(engine, &asset_id, req.asset_kind.as_deref());
        return Ok(Some(SyncFinalizeResponse {
            asset_id,
            commit_id: existing_ver.id,
            branch_name: existing_ver.branch_name,
            idempotent_replay: true,
            manifest_verified: true,
            file_count: existing_ver.file_count,
        }));
    }
    Ok(None)
}

/// Phase 1 of lock-free `sync_finalize`: locates all chunks/blobs on disk and verifies newly
/// uploaded chunked files via single-pass `verify_with_scratch` completely WITHOUT holding `VaultEngine`.
/// Unchanged `file_hash` entries already present in `existing_chunked_layouts` skip full re-hashing
/// (still validating contiguous chunk offsets, sum of raw sizes, and physical chunk presence).
pub fn preverify_sync_finalize_files(
    cas: &vault_core::CasStore,
    req: &SyncFinalizeRequest,
) -> Result<Vec<PreverifiedSyncFile>, ApiError> {
    let empty = HashMap::new();
    preverify_sync_finalize_files_with_existing(cas, req, &empty)
}

pub fn preverify_sync_finalize_files_with_existing(
    cas: &vault_core::CasStore,
    req: &SyncFinalizeRequest,
    existing_chunked_layouts: &HashMap<String, (u64, Vec<vault_core::FileChunkRef>)>,
) -> Result<Vec<PreverifiedSyncFile>, ApiError> {
    if req.commit_id.trim().is_empty() {
        return Err(ApiError::bad_request("commitId cannot be empty"));
    }
    let _ = vault_core::v2_engine::validate_ref_name(&req.branch_name)?;

    let mut scratch: Option<vault_core::VerifyScratch> = None;
    let mut verified = Vec::with_capacity(req.files.len());
    for f in &req.files {
        let _ = vault_core::normalize_rel_path(&f.rel_path)?;
        let fh = f.file_hash.trim().to_ascii_lowercase();
        let is_chunked = f
            .layout_kind
            .as_deref()
            .map(|k| k.eq_ignore_ascii_case("chunked"))
            .unwrap_or(!f.chunks.is_empty());

        if is_chunked {
            let mut layout_rows = Vec::with_capacity(f.chunks.len());
            let mut resolved_slices = Vec::with_capacity(f.chunks.len());
            let mut expected_off = 0u64;
            for cr in &f.chunks {
                if cr.offset != expected_off {
                    return Err(ApiError::bad_request(format!(
                        "Non-contiguous chunk offset in {}: {} != {expected_off}",
                        f.rel_path, cr.offset
                    )));
                }
                let ch = cr.chunk_hash.trim().to_ascii_lowercase();
                let (path, codec, stored_sz) = cas
                    .locate_existing_chunk(&ch)?
                    .ok_or_else(|| ApiError::missing_dependency(vec![format!("chunk:{ch}")]))?;
                layout_rows.push((cr.ordinal, cr.offset, ch.clone(), cr.raw_size, stored_sz, codec));
                resolved_slices.push(vault_core::ResolvedChunkSlice {
                    ordinal: cr.ordinal,
                    offset: cr.offset,
                    raw_size: cr.raw_size,
                    chunk_hash: ch,
                    path,
                    codec,
                });
                expected_off += cr.raw_size;
            }
            if expected_off != f.raw_size {
                return Err(ApiError::bad_request(format!(
                    "Chunk sizes sum {expected_off} != file rawSize {} for {}",
                    f.raw_size, f.rel_path
                )));
            }

            // Only skip re-hashing when `raw_size` and every `(ordinal, offset, chunk_hash, raw_size)`
            // match the DB's authoritative `file_chunks` layout 1:1 (and all chunks exist on disk).
            let matches_existing = existing_chunked_layouts
                .get(&fh)
                .map(|(db_raw_size, db_chunks)| {
                    f.raw_size == *db_raw_size
                        && f.chunks.len() == db_chunks.len()
                        && f.chunks.iter().zip(db_chunks.iter()).all(|(req_c, db_c)| {
                            req_c.ordinal == db_c.ordinal
                                && req_c.offset == db_c.offset
                                && req_c.raw_size == db_c.raw_size
                                && req_c
                                    .chunk_hash
                                    .trim()
                                    .eq_ignore_ascii_case(&db_c.chunk_hash)
                        })
                })
                .unwrap_or(false);

            if !matches_existing {
                let handle = vault_core::ArchivedFileHandle::from_resolved_chunks(
                    fh.clone(),
                    f.raw_size,
                    resolved_slices,
                );
                let s = scratch.get_or_insert_with(vault_core::VerifyScratch::new);
                let (_len, actual) = handle.verify_with_scratch(s)?;
                if actual != fh {
                    return Err(ApiError::from(vault_core::VaultError::IntegrityMismatch {
                        hash: fh,
                        actual,
                    }));
                }
            }

            verified.push(PreverifiedSyncFile::Chunked {
                file_hash: fh,
                raw_size: f.raw_size,
                chunker_id: f
                    .chunker_id
                    .clone()
                    .unwrap_or_else(|| "m3-sync".to_string()),
                layout_rows,
            });
        } else if let Some((_p, comp, stored_sz)) = cas.locate_existing_blob(&fh)? {
            verified.push(PreverifiedSyncFile::WholeBlob {
                file_hash: fh,
                raw_size: f.raw_size,
                compression: comp,
                stored_size: stored_sz,
            });
        } else {
            verified.push(PreverifiedSyncFile::NeedsDbAvailabilityCheck {
                file_hash: fh,
                rel_path: f.rel_path.clone(),
            });
        }
    }

    Ok(verified)
}

/// Collects chunked `file_layouts` + authoritative `file_chunks` already present in DB so
/// `sync_finalize` can skip full re-hashing ONLY when the incoming chunk manifest matches 1:1.
pub fn collect_existing_chunked_layouts(
    engine: &VaultEngine,
    req: &SyncFinalizeRequest,
) -> HashMap<String, (u64, Vec<vault_core::FileChunkRef>)> {
    let mut existing = HashMap::new();
    for f in &req.files {
        let is_chunked = f
            .layout_kind
            .as_deref()
            .map(|k| k.eq_ignore_ascii_case("chunked"))
            .unwrap_or(!f.chunks.is_empty());
        if !is_chunked {
            continue;
        }
        let fh = f.file_hash.trim().to_ascii_lowercase();
        if existing.contains_key(&fh) {
            continue;
        }
        if let Ok(Some(layout)) = engine.db().get_file_layout(&fh) {
            if layout.layout_kind == vault_core::LayoutKind::Chunked {
                if let Ok(db_chunks) = engine.db().list_file_chunks(&fh) {
                    if !db_chunks.is_empty() {
                        existing.insert(fh, (layout.raw_size, db_chunks));
                    }
                }
            }
        }
    }
    existing
}

/// Phase 2 of lock-free `sync_finalize`: commits pre-verified manifest inside a fast SQLite transaction.
pub fn handle_sync_finalize_preverified(
    engine: &VaultEngine,
    req: SyncFinalizeRequest,
    preverified: Vec<PreverifiedSyncFile>,
) -> Result<SyncFinalizeResponse, ApiError> {
    if req.commit_id.trim().is_empty() {
        return Err(ApiError::bad_request("commitId cannot be empty"));
    }

    // Resolve or create character -> skin -> variant -> asset
    let (asset_id, variant_id) = if let Some(ref aid) = req.asset_id {
        if let Ok((a, Some(v))) = engine.db().resolve_asset_ids(aid) {
            (a, v)
        } else {
            ensure_synced_asset(engine, &req)?
        }
    } else {
        ensure_synced_asset(engine, &req)?
    };

    // Check existing commit state (idempotent replay ONLY when already Complete; promote otherwise!)
    let mut promoting_existing_state: Option<CommitSyncState> = None;
    if let Some(ref key) = req.idempotency_key {
        let clean = key.trim();
        if !clean.is_empty() {
            if let Some(existing_vid) = engine.db().get_idempotent_commit(clean, &asset_id)? {
                if let Ok(existing_ver) = engine.db().get_version(&existing_vid) {
                    if existing_ver.sync_state == CommitSyncState::Complete {
                        maybe_self_heal_asset_kind(
                            engine,
                            &asset_id,
                            req.asset_kind.as_deref(),
                        );
                        let existing_files = engine.db().list_version_files(&existing_vid)?;
                        return Ok(SyncFinalizeResponse {
                            asset_id,
                            commit_id: existing_vid,
                            branch_name: req.branch_name,
                            idempotent_replay: true,
                            manifest_verified: true,
                            file_count: existing_files.len() as u64,
                        });
                    }
                }
            }
        }
    }
    if let Ok(existing_ver) = engine.db().get_version(&req.commit_id) {
        if existing_ver.sync_state == CommitSyncState::Complete {
            maybe_self_heal_asset_kind(engine, &asset_id, req.asset_kind.as_deref());
            return Ok(SyncFinalizeResponse {
                asset_id,
                commit_id: existing_ver.id,
                branch_name: existing_ver.branch_name,
                idempotent_replay: true,
                manifest_verified: true,
                file_count: existing_ver.file_count,
            });
        }
        promoting_existing_state = Some(existing_ver.sync_state);
    }

    // Check expectedHeadId concurrency BEFORE mutating anything!
    let branch_name = vault_core::v2_engine::validate_ref_name(&req.branch_name)?;
    let actual_head = engine
        .db()
        .get_ref(&asset_id, RefKind::Branch, &branch_name)?
        .map(|r| r.target_version_id);
    if let Some(ref exp_raw) = req.expected_head_id {
        let exp_norm = if exp_raw.trim().is_empty() {
            None
        } else {
            Some(exp_raw.trim().to_string())
        };
        let head_is_self = promoting_existing_state.is_some()
            && actual_head.as_deref() == Some(req.commit_id.as_str());
        if !head_is_self && exp_norm != actual_head {
            return Err(ApiError::from(vault_core::VaultError::HeadMoved {
                expected_head_id: exp_norm,
                actual_head_id: actual_head,
            }));
        }
    }

    // Verify parent commits exist if specified (never silently drop parent ancestry!)
    for pid in &req.parent_commit_ids {
        if engine.db().get_version(pid).is_err() {
            return Err(ApiError::missing_dependency(vec![format!(
                "Parent commit missing on server: {pid}"
            )]));
        }
    }

    // Fallback DB check only for files not located as whole_blob (e.g. already stored as chunked layout)
    for pf in &preverified {
        if let PreverifiedSyncFile::NeedsDbAvailabilityCheck {
            file_hash,
            rel_path,
        } = pf
        {
            if !vault_core::is_archived_file_available(engine.db(), engine.cas(), file_hash) {
                return Err(ApiError::missing_dependency(vec![format!(
                    "blob:{file_hash} ({rel_path})"
                )]));
            }
        }
    }

    // Publish commit atomically inside SQLite transaction!
    let now = req
        .created_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let total_raw_size: u64 = req.files.iter().map(|f| f.raw_size).sum();
    let parent_single = req.parent_commit_ids.first().cloned();
    let file_count_u64 = req.files.len() as u64;
    let now_sync = Utc::now().to_rfc3339();
    let version = Version {
        id: req.commit_id.clone(),
        variant_id: variant_id.clone(),
        parent_version_id: parent_single,
        branch_name: branch_name.clone(),
        version_label: req.version_label.clone(),
        message: req.message.clone(),
        is_release: req.is_release,
        source_type: SourceType::Snapshot,
        source_ref: Some("v2-sync".to_string()),
        thumbnail_path: req.thumbnail_path.clone(),
        total_raw_size,
        total_stored_size: 0,
        file_count: file_count_u64,
        pmx_stats: req.pmx_stats.clone(),
        created_at: now,
        sync_state: CommitSyncState::Complete,
        origin_node_id: String::new(),
        origin_node_name: String::new(),
        uploaded_files: file_count_u64,
        total_files: file_count_u64,
        uploaded_bytes: total_raw_size,
        total_bytes: total_raw_size,
        sync_updated_at: now_sync.clone(),
    };

    engine.db().begin_immediate()?;
    let tx_res: Result<(), ApiError> = (|| {
        for pf in &preverified {
            match pf {
                PreverifiedSyncFile::Chunked {
                    file_hash,
                    raw_size,
                    chunker_id,
                    layout_rows,
                } => {
                    engine.db().record_chunked_file_layout(
                        file_hash,
                        *raw_size,
                        chunker_id,
                        layout_rows,
                    )?;
                }
                PreverifiedSyncFile::WholeBlob {
                    file_hash,
                    raw_size,
                    compression,
                    stored_size,
                } => {
                    if engine.db().get_blob(file_hash)?.is_none() {
                        let _ = engine.db().ensure_blob_present(
                            file_hash,
                            *raw_size,
                            *stored_size,
                            *compression,
                        );
                    }
                }
                PreverifiedSyncFile::NeedsDbAvailabilityCheck { .. } => {}
            }
        }

        if promoting_existing_state.is_none() {
            engine.db().insert_version(&version)?;
            if !req.parent_commit_ids.is_empty() {
                engine
                    .db()
                    .insert_commit_parents(&version.id, &req.parent_commit_ids)?;
            }
        }
        let existing_rel_set: HashSet<String> = if promoting_existing_state.is_some() {
            engine
                .db()
                .list_version_files(&version.id)?
                .into_iter()
                .map(|vf| vf.rel_path)
                .collect()
        } else {
            HashSet::new()
        };
        for f in &req.files {
            let norm_rel = vault_core::normalize_rel_path(&f.rel_path)?;
            if existing_rel_set.contains(&norm_rel) {
                continue;
            }
            let fh = f.file_hash.trim().to_ascii_lowercase();
            engine.db().increment_blob_ref_count(&fh)?;
            let vf = VersionFile {
                id: uuid::Uuid::new_v4().to_string(),
                version_id: version.id.clone(),
                rel_path: norm_rel,
                abs_source_path: String::new(),
                role: f.role,
                blake3_hash: fh,
                raw_size: f.raw_size,
                stored_size: 0,
                mtime: f.mtime,
            };
            engine.db().insert_version_file(&vf)?;
        }
        engine
            .db()
            .advance_branch_ref(&asset_id, &branch_name, &version.id, "v2_sync")?;
        if let Some(ref key) = req.idempotency_key {
            let clean = key.trim();
            if !clean.is_empty() {
                engine
                    .db()
                    .record_idempotent_commit(clean, &asset_id, &version.id)?;
            }
        }
        if branch_name == vault_core::DEFAULT_BRANCH {
            engine.db().update_variant_active_version(
                &variant_id,
                Some(&version.id),
                req.pmx_stats.as_ref(),
                req.thumbnail_path.as_deref(),
            )?;
        }
        apply_synced_asset_kind(engine, &asset_id, req.asset_kind.as_deref());
        if !req.variant_tags.is_empty() {
            if let Err(err) = engine.db().update_variant_metadata(
                &variant_id,
                vault_core::UpdateVariantInput {
                    name: None,
                    character_name: None,
                    skin_name: None,
                    work_dir: None,
                    tags: Some(req.variant_tags.clone()),
                },
            ) {
                tracing::warn!(
                    "sync_finalize failed to update variant tags for variant '{variant_id}': {err}"
                );
                return Err(err.into());
            }
        }
        Ok(())
    })();

    match tx_res {
        Ok(()) => {
            engine.db().commit_tx()?;
            if promoting_existing_state.is_some() {
                // Completes promotion: clears pending_commit_files, sets sync_state='complete',
                // updates exact totals from the newly inserted version_files, and recomputes ref counts.
                engine.promote_placeholder_commit(&version.id)?;
            }
            Ok(SyncFinalizeResponse {
                asset_id,
                commit_id: version.id,
                branch_name,
                idempotent_replay: false,
                manifest_verified: true,
                file_count: req.files.len() as u64,
            })
        }
        Err(err) => {
            engine.db().rollback_tx();
            Err(err)
        }
    }
}

pub fn handle_sync_finalize_core(
    engine: &VaultEngine,
    req: SyncFinalizeRequest,
) -> Result<SyncFinalizeResponse, ApiError> {
    if let Some(replay) = check_sync_finalize_idempotent(engine, &req)? {
        return Ok(replay);
    }
    let existing_chunked = collect_existing_chunked_layouts(engine, &req);
    let preverified =
        preverify_sync_finalize_files_with_existing(engine.cas(), &req, &existing_chunked)?;
    handle_sync_finalize_preverified(engine, req, preverified)
}

fn ensure_synced_asset(
    engine: &VaultEngine,
    req: &SyncFinalizeRequest,
) -> Result<(String, String), ApiError> {
    let skin_name = if req.skin_name.trim().is_empty() {
        "默认"
    } else {
        req.skin_name.trim()
    };
    let var_name = if req.variant_name.trim().is_empty() {
        req.character_name.as_str()
    } else {
        req.variant_name.trim()
    };
    let wd = if req.variant_work_dir.trim().is_empty() {
        format!("synced/{}/{}/{}", req.character_name, skin_name, var_name)
    } else {
        req.variant_work_dir.clone()
    };
    Ok(engine.db().ensure_synced_variant_with_id(
        req.asset_id.as_deref(),
        &req.character_name,
        skin_name,
        var_name,
        &wd,
    )?)
}

#[allow(dead_code)]
pub fn _keep_imports_used() -> (Duration, CompressionKind, BindOrFetchInput, CreateShelfInput, PlanWorkspaceActionInput, WorkspaceSubmitInput) {
    unreachable!()
}
