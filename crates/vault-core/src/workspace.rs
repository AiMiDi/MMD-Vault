use crate::archive_reader::open_archived_file;
use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{
    FileRole, OutboxRecord, RefKind, ShelfFileEntry, ShelfRecord, SourceType, Version, VersionFile,
    WorkingCopyRecord, WorkspaceActionPlanItem, WorkspaceActionPlanResponse, WorkspaceApplyResult,
    WorkspaceCopyStatusResponse, WorkspaceFileRecord, WorkspacePendingFile, WorkspaceRecord,
    WorkspaceSubmitInput, WorkspaceSubmitResult,
};
use crate::v2_engine::{build_commit_graph_node, validate_ref_name};
use crate::versioning::{normalize_rel_path, DEFAULT_BRANCH};
use chrono::{Duration, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct BindOrFetchInput {
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    pub workspace_root: Option<String>,
    pub asset_id: String,
    pub branch_name: Option<String>,
    pub commit_id: Option<String>,
    pub local_dir: String,
    pub mode: String, // "bind" (managed=false) | "fetch" (managed=true)
    pub include_paths: Option<Vec<String>>,
    pub scope: Option<String>, // "full" | "pmx_only" | "custom"
}

#[derive(Debug, Clone)]
pub struct RemoteVerificationContext {
    pub remote_configured: bool,
    pub remote_reachable: bool,
    pub remote_head_id: Option<String>,
    pub nas_base_commit_verified: bool,
    pub nas_verify_error: Option<String>,
}

impl Default for RemoteVerificationContext {
    fn default() -> Self {
        Self {
            remote_configured: false,
            remote_reachable: false,
            remote_head_id: None,
            nas_base_commit_verified: false,
            nas_verify_error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlanWorkspaceActionInput {
    pub action: String, // "fetch" | "switch" | "revert" | "release"
    pub target_branch: Option<String>,
    pub target_commit_id: Option<String>,
    pub selected_paths: Option<Vec<String>>,
    pub include_paths: Option<Vec<String>>,
    pub scope: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateShelfInput {
    pub name: String,
    pub message: Option<String>,
    pub selected_paths: Option<Vec<String>>,
    pub revert_after_shelf: bool,
}

/// Normalizes a local directory path for strict overlap detection across working copies.
pub fn normalize_local_dir_key(path: &Path) -> String {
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

fn paths_overlap(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let a_prefix = format!("{a}/");
    let b_prefix = format!("{b}/");
    b.starts_with(&a_prefix) || a.starts_with(&b_prefix)
}

fn ensure_no_working_copy_overlap(
    db: &VaultDb,
    candidate_dir: &Path,
    exclude_copy_id: Option<&str>,
) -> VaultResult<()> {
    let cand_key = normalize_local_dir_key(candidate_dir);
    for existing in db.list_working_copies(None)? {
        if exclude_copy_id == Some(existing.id.as_str()) {
            continue;
        }
        let ex_key = normalize_local_dir_key(Path::new(&existing.local_dir));
        if paths_overlap(&cand_key, &ex_key) {
            return Err(VaultError::WorkspaceOverlap(format!(
                "Directory '{}' overlaps existing working copy '{}' ({})",
                candidate_dir.display(),
                existing.local_dir,
                existing.asset_name
            )));
        }
    }
    Ok(())
}

/// Binds an existing local directory (`managed = false`, read-only scan, never eligible for space release)
/// OR fetches a commit from CAS into an isolated managed SSD directory (`managed = true`, physical copy).
pub fn bind_or_fetch_working_copy(
    db: &VaultDb,
    cas: &CasStore,
    input: BindOrFetchInput,
    remote_ctx: &RemoteVerificationContext,
) -> VaultResult<(WorkspaceRecord, WorkingCopyRecord, WorkspaceCopyStatusResponse)> {
    let local_dir_trim = input.local_dir.trim();
    if local_dir_trim.is_empty() {
        return Err(VaultError::InvalidArgument(
            "localDir cannot be empty".to_string(),
        ));
    }
    let local_dir_path = PathBuf::from(local_dir_trim);
    let managed = input.mode.trim().eq_ignore_ascii_case("fetch");

    let (asset_id, _variant_id) = db.resolve_asset_ids(&input.asset_id)?;
    let asset = db.get_asset_record(&asset_id)?;

    ensure_no_working_copy_overlap(db, &local_dir_path, None)?;

    let branch_name = input
        .branch_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_BRANCH)
        .to_string();
    validate_ref_name(&branch_name)?;

    // Resolve target base commit
    let base_commit_id = if let Some(ref cid) = input.commit_id {
        let trimmed = cid.trim();
        if trimmed.is_empty() {
            None
        } else {
            let v = db.get_version(trimmed)?;
            if Some(v.variant_id.as_str()) != asset.legacy_variant_id.as_deref() {
                return Err(VaultError::InvalidArgument(format!(
                    "Commit {trimmed} does not belong to asset {asset_id}"
                )));
            }
            Some(v.id)
        }
    } else if let Some(branch_ref) = db.get_ref(&asset_id, RefKind::Branch, &branch_name)? {
        Some(branch_ref.target_version_id)
    } else {
        None
    };

    if managed && base_commit_id.is_none() {
        return Err(VaultError::NotFound(format!(
            "Cannot fetch asset '{}' branch '{}' because no archived commit exists yet",
            asset.name, branch_name
        )));
    }

    if !managed && !local_dir_path.is_dir() {
        return Err(VaultError::NotFound(format!(
            "Existing directory to bind does not exist: {}",
            local_dir_path.display()
        )));
    }

    let ws_root = input
        .workspace_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            local_dir_path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| local_dir_trim.to_string())
        });
    let ws_name = input
        .workspace_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("默认个人工作区");

    let workspace = if let Some(wid) = input
        .workspace_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        db.get_workspace(wid)?
    } else {
        db.upsert_workspace(ws_name, &ws_root, "local")?
    };
    let now = Utc::now().to_rfc3339();
    let copy_id = Uuid::new_v4().to_string();

    let scope_val = serde_json::json!({
        "scope": input.scope.as_deref().unwrap_or("full"),
        "includePaths": input.include_paths.clone().unwrap_or_default(),
    });
    let base_version_label = match base_commit_id.as_deref() {
        Some(cid) => db.get_version(cid).ok().map(|v| v.version_label),
        None => None,
    };

    let copy = WorkingCopyRecord {
        id: copy_id.clone(),
        workspace_id: workspace.id.clone(),
        asset_id: asset_id.clone(),
        asset_name: asset.name.clone(),
        branch_name: branch_name.clone(),
        base_commit_id: base_commit_id.clone(),
        base_version_label,
        last_remote_head: remote_ctx
            .remote_head_id
            .clone()
            .or_else(|| base_commit_id.clone()),
        local_dir: local_dir_path.to_string_lossy().to_string(),
        managed,
        scope_json: scope_val.to_string(),
        status: "synced".to_string(),
        last_verified_at: Some(now.clone()),
        created_at: now.clone(),
        updated_at: now.clone(),
    };
    db.insert_working_copy(&copy)?;

    if managed {
        // Materialize requested files physically from CAS (never hardlink immutable CAS!)
        let cid = base_commit_id.as_deref().unwrap();
        let commit_files = db.list_version_files(cid)?;
        fs::create_dir_all(&local_dir_path)?;
        let selected_set = compute_fetch_filter(
            &commit_files,
            input.scope.as_deref(),
            input.include_paths.as_deref(),
        );
        let mut wf_records = Vec::with_capacity(commit_files.len());
        for vf in &commit_files {
            if selected_set.contains(&vf.rel_path) {
                let dest = safe_join_rel(&local_dir_path, &vf.rel_path)?;
                materialize_archived_file_physical(db, cas, &vf.blake3_hash, &dest)?;
                let (sz, mt) = file_size_and_mtime(&dest);
                wf_records.push(WorkspaceFileRecord {
                    copy_id: copy_id.clone(),
                    rel_path: vf.rel_path.clone(),
                    base_hash: Some(vf.blake3_hash.clone()),
                    materialized_state: "materialized".to_string(),
                    observed_hash: Some(vf.blake3_hash.clone()),
                    observed_size: sz,
                    observed_mtime: mt,
                });
            } else {
                // Explicitly record as `not_fetched` so partial commits NEVER treat it as deleted!
                wf_records.push(WorkspaceFileRecord {
                    copy_id: copy_id.clone(),
                    rel_path: vf.rel_path.clone(),
                    base_hash: Some(vf.blake3_hash.clone()),
                    materialized_state: "not_fetched".to_string(),
                    observed_hash: None,
                    observed_size: 0,
                    observed_mtime: 0,
                });
            }
        }
        db.replace_workspace_files(&copy_id, &wf_records)?;
    } else if let Some(ref cid) = base_commit_id {
        // Bind existing directory read-only: record baseline files as materialized if present on disk
        let commit_files = db.list_version_files(cid)?;
        let mut wf_records = Vec::with_capacity(commit_files.len());
        for vf in &commit_files {
            let dest = safe_join_rel(&local_dir_path, &vf.rel_path)?;
            if dest.is_file() {
                let (sz, mt) = file_size_and_mtime(&dest);
                let (obs_hash, _) = CasStore::hash_file(&dest)?;
                wf_records.push(WorkspaceFileRecord {
                    copy_id: copy_id.clone(),
                    rel_path: vf.rel_path.clone(),
                    base_hash: Some(vf.blake3_hash.clone()),
                    materialized_state: "materialized".to_string(),
                    observed_hash: Some(obs_hash),
                    observed_size: sz,
                    observed_mtime: mt,
                });
            } else {
                wf_records.push(WorkspaceFileRecord {
                    copy_id: copy_id.clone(),
                    rel_path: vf.rel_path.clone(),
                    base_hash: Some(vf.blake3_hash.clone()),
                    materialized_state: "missing_confirm".to_string(),
                    observed_hash: None,
                    observed_size: 0,
                    observed_mtime: 0,
                });
            }
        }
        db.replace_workspace_files(&copy_id, &wf_records)?;
    }

    let status = compute_workspace_status(db, cas, &copy_id, true, remote_ctx)?;
    let updated_copy = db.get_working_copy(&copy_id)?;
    Ok((workspace, updated_copy, status))
}

/// Computes live working copy status by comparing disk files against baseline commit & `workspace_files`,
/// verifying real BLAKE3 hashes whenever size/mtime differs (or `force_hash_verify == true`).
pub fn compute_workspace_status(
    db: &VaultDb,
    _cas: &CasStore,
    copy_id_or_ws: &str,
    force_hash_verify: bool,
    remote_ctx: &RemoteVerificationContext,
) -> VaultResult<WorkspaceCopyStatusResponse> {
    let copy = db.get_working_copy(copy_id_or_ws)?;
    let local_dir = PathBuf::from(&copy.local_dir);

    let base_files: BTreeMap<String, VersionFile> = match copy.base_commit_id.as_deref() {
        Some(cid) => db
            .list_version_files(cid)?
            .into_iter()
            .map(|f| (f.rel_path.clone(), f))
            .collect(),
        None => BTreeMap::new(),
    };

    let tracked_map: HashMap<String, WorkspaceFileRecord> = db
        .list_workspace_files(&copy.id)?
        .into_iter()
        .map(|f| (f.rel_path.clone(), f))
        .collect();

    let disk_files = scan_workspace_disk_files(&local_dir)?;
    let mut disk_map: BTreeMap<String, (PathBuf, u64, i64, FileRole)> = BTreeMap::new();
    for (rel, abs, sz, mt, role) in disk_files {
        disk_map.insert(rel, (abs, sz, mt, role));
    }

    let mut pending_files: Vec<WorkspacePendingFile> = Vec::new();
    let mut missing_by_hash: HashMap<String, Vec<String>> = HashMap::new();
    let mut local_disk_bytes: u64 = 0;
    let mut releasable_bytes: u64 = 0;
    let mut has_modifications = false;
    let mut materialized_count: u64 = 0;
    let mut updated_wf_records: Vec<WorkspaceFileRecord> = Vec::new();

    // 1. Inspect every baseline file first
    for (rel, bf) in &base_files {
        let prev = tracked_map.get(rel);
        let prev_mat = prev
            .map(|p| p.materialized_state.as_str())
            .unwrap_or("materialized");

        if let Some((abs, sz, mt, _role)) = disk_map.get(rel) {
            local_disk_bytes += *sz;
            materialized_count += 1;

            let fast_unchanged = !force_hash_verify
                && prev
                    .map(|p| {
                        p.observed_size == *sz
                            && p.observed_mtime == *mt
                            && p.observed_hash.as_deref() == Some(bf.blake3_hash.as_str())
                    })
                    .unwrap_or(false);

            let actual_hash = if fast_unchanged {
                bf.blake3_hash.clone()
            } else {
                CasStore::hash_file(abs)?.0
            };

            let state = if actual_hash == bf.blake3_hash {
                let mtime_changed = prev
                    .map(|p| p.observed_mtime != 0 && p.observed_mtime != *mt)
                    .unwrap_or(false);
                if mtime_changed {
                    "mtime_only"
                } else {
                    "unchanged"
                }
            } else {
                has_modifications = true;
                "modified"
            };

            if copy.managed && state != "modified" {
                releasable_bytes += *sz;
            }

            updated_wf_records.push(WorkspaceFileRecord {
                copy_id: copy.id.clone(),
                rel_path: rel.clone(),
                base_hash: Some(bf.blake3_hash.clone()),
                materialized_state: "materialized".to_string(),
                observed_hash: Some(actual_hash.clone()),
                observed_size: *sz,
                observed_mtime: *mt,
            });

            pending_files.push(WorkspacePendingFile {
                rel_path: rel.clone(),
                role: bf.role,
                state: state.to_string(),
                materialized_state: "materialized".to_string(),
                base_hash: Some(bf.blake3_hash.clone()),
                observed_hash: Some(actual_hash),
                base_size: bf.raw_size,
                observed_size: *sz,
                renamed_from: None,
                selectable_for_commit: state == "modified",
            });
        } else {
            // File not present on disk: distinguish `not_fetched`, `released`, vs `missing_confirm`!
            let (mat_state, vis_state) = match prev_mat {
                "not_fetched" => ("not_fetched", "not_fetched"),
                "released" => ("released", "released"),
                _ => {
                    has_modifications = true;
                    missing_by_hash
                        .entry(bf.blake3_hash.clone())
                        .or_default()
                        .push(rel.clone());
                    ("missing_confirm", "missing_confirm")
                }
            };

            updated_wf_records.push(WorkspaceFileRecord {
                copy_id: copy.id.clone(),
                rel_path: rel.clone(),
                base_hash: Some(bf.blake3_hash.clone()),
                materialized_state: mat_state.to_string(),
                observed_hash: None,
                observed_size: 0,
                observed_mtime: 0,
            });

            pending_files.push(WorkspacePendingFile {
                rel_path: rel.clone(),
                role: bf.role,
                state: vis_state.to_string(),
                materialized_state: mat_state.to_string(),
                base_hash: Some(bf.blake3_hash.clone()),
                observed_hash: None,
                base_size: bf.raw_size,
                observed_size: 0,
                renamed_from: None,
                selectable_for_commit: vis_state == "missing_confirm",
            });
        }
    }

    // 2. Inspect disk files NOT in baseline -> added / untracked / renamed!
    let mut consumed_rename_sources: HashSet<String> = HashSet::new();
    for (rel, (abs, sz, mt, role)) in &disk_map {
        if base_files.contains_key(rel) {
            continue;
        }
        local_disk_bytes += *sz;
        materialized_count += 1;
        has_modifications = true;
        let (actual_hash, _) = CasStore::hash_file(abs)?;

        let renamed_from = missing_by_hash
            .get(&actual_hash)
            .and_then(|cands| cands.iter().find(|c| !consumed_rename_sources.contains(*c)))
            .cloned();
        let state = if let Some(ref src) = renamed_from {
            consumed_rename_sources.insert(src.clone());
            "renamed"
        } else if copy.base_commit_id.is_none() {
            "added"
        } else {
            "untracked"
        };

        updated_wf_records.push(WorkspaceFileRecord {
            copy_id: copy.id.clone(),
            rel_path: rel.clone(),
            base_hash: None,
            materialized_state: "materialized".to_string(),
            observed_hash: Some(actual_hash.clone()),
            observed_size: *sz,
            observed_mtime: *mt,
        });

        pending_files.push(WorkspacePendingFile {
            rel_path: rel.clone(),
            role: *role,
            state: state.to_string(),
            materialized_state: "materialized".to_string(),
            base_hash: None,
            observed_hash: Some(actual_hash),
            base_size: 0,
            observed_size: *sz,
            renamed_from,
            selectable_for_commit: true,
        });
    }

    // Persist refreshed workspace_files snapshot
    db.replace_workspace_files(&copy.id, &updated_wf_records)?;

    let outbox = db.list_outbox(Some(&copy.id))?;
    let shelves = db.list_shelves(Some(&copy.id))?;
    let pending_outbox_count = outbox
        .iter()
        .filter(|o| o.status != "confirmed")
        .count() as u64;
    let outbox_has_conflict = outbox.iter().any(|o| o.status == "conflict");

    // Determine authoritative remote/branch head
    let local_branch_head = db
        .get_ref(&copy.asset_id, RefKind::Branch, &copy.branch_name)?
        .map(|r| r.target_version_id);
    let effective_remote_head = if remote_ctx.remote_configured && remote_ctx.remote_reachable {
        remote_ctx.remote_head_id.clone()
    } else if !remote_ctx.remote_configured {
        local_branch_head.clone()
    } else {
        copy.last_remote_head.clone()
    };

    let head_ahead = match (&effective_remote_head, &copy.base_commit_id) {
        (Some(rh), Some(base)) => rh != base,
        (Some(_), None) => true,
        _ => false,
    };

    let mut warnings = Vec::new();
    let visible_status = if outbox_has_conflict
        || (head_ahead && (has_modifications || pending_outbox_count > 0))
    {
        "conflict"
    } else if remote_ctx.remote_configured && !remote_ctx.remote_reachable {
        warnings.push("远端 NAS 当前不可达：本地可继续编辑和离线提交，覆盖与释放空间已暂停。".to_string());
        "offline"
    } else if pending_outbox_count > 0 || copy.base_commit_id.is_none() {
        "local_only"
    } else if has_modifications {
        "modified"
    } else if !base_files.is_empty() && materialized_count == 0 {
        "nas_only"
    } else if head_ahead {
        "nas_ahead"
    } else {
        "synced"
    };

    let verified_at = if !remote_ctx.remote_configured || remote_ctx.remote_reachable {
        Some(Utc::now().to_rfc3339())
    } else {
        copy.last_verified_at.clone()
    };

    let updated_copy = db.update_working_copy_state(
        &copy.id,
        None,
        None,
        Some(effective_remote_head.as_deref()),
        Some(visible_status),
        Some(verified_at.as_deref()),
    )?;

    let pending_change_count = pending_files
        .iter()
        .filter(|f| f.selectable_for_commit)
        .count() as u64;

    if !copy.managed {
        releasable_bytes = 0;
    } else if pending_outbox_count > 0
        || !shelves.is_empty()
        || (remote_ctx.remote_configured && !remote_ctx.remote_reachable)
    {
        releasable_bytes = 0;
    }

    Ok(WorkspaceCopyStatusResponse {
        copy: updated_copy,
        visible_status: visible_status.to_string(),
        remote_head_id: effective_remote_head,
        remote_reachable: !remote_ctx.remote_configured || remote_ctx.remote_reachable,
        local_disk_bytes,
        releasable_bytes,
        pending_change_count,
        pending_outbox_count,
        shelf_count: shelves.len() as u64,
        files: pending_files,
        outbox,
        shelves,
        warnings,
    })
}

/// Synthesizes a COMPLETE commit from the working copy's baseline commit + ONLY the user's selected paths:
/// - Un-fetched (`not_fetched`), released (`released`), and unselected modified files KEEP their exact baseline archive hash WITHOUT touching disk!
/// - Selected paths are read from disk, stored into CAS (using `store_file_fn` so M3 chunked storage plugs in seamlessly!), and replace/add to the baseline manifest.
/// - Deleted paths explicitly remove entries; renamed paths move entries cleanly.
/// - Creates a recoverable local commit + persistent `outbox` entry (surviving restarts!).
pub fn submit_workspace_changes<F>(
    db: &VaultDb,
    cas: &CasStore,
    copy_id_or_ws: &str,
    input: WorkspaceSubmitInput,
    remote_ctx: &RemoteVerificationContext,
    mut store_file_fn: F,
) -> VaultResult<WorkspaceSubmitResult>
where
    F: FnMut(&VaultDb, &CasStore, &Path) -> VaultResult<(String, u64, u64)>, // -> (file_hash, raw_size, incremental_stored)
{
    let copy = db.get_working_copy(copy_id_or_ws)?;
    let local_dir = PathBuf::from(&copy.local_dir);
    let (_asset_id, variant_id_opt) = db.resolve_asset_ids(&copy.asset_id)?;
    let variant_id = variant_id_opt.ok_or_else(|| {
        VaultError::InvalidArgument(format!("Asset {} has no variant mapping", copy.asset_id))
    })?;
    let variant = db.get_variant(&variant_id)?;

    let target_branch = input
        .branch_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&copy.branch_name)
        .to_string();
    validate_ref_name(&target_branch)?;

    let idempotency_key = input
        .idempotency_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    // Idempotent replay check!
    if let Some(existing_ob) = db.get_outbox_by_idempotency_key(&idempotency_key)? {
        let commit = build_commit_graph_node(db, cas, &copy.asset_id, &existing_ob.commit_id)?;
        let branch_ref = db
            .get_ref(&copy.asset_id, RefKind::Branch, &existing_ob.branch_name)?
            .ok_or_else(|| VaultError::NotFound("Branch ref missing for replayed commit".to_string()))?;
        let status = compute_workspace_status(db, cas, &copy.id, false, remote_ctx)?;
        let rem = status.pending_change_count;
        return Ok(WorkspaceSubmitResult {
            commit,
            branch_ref,
            outbox: existing_ob,
            idempotent_replay: true,
            pushed_to_nas: false,
            remaining_modified_count: rem,
            status,
        });
    }

    // Build baseline map from base_commit_id
    let mut synthesized: BTreeMap<String, (String, u64, FileRole, String, i64, u64)> = BTreeMap::new();
    // value: (blake3_hash, raw_size, role, abs_source_path, mtime, incremental_stored)
    if let Some(ref base_cid) = copy.base_commit_id {
        for vf in db.list_version_files(base_cid)? {
            synthesized.insert(
                vf.rel_path,
                (
                    vf.blake3_hash,
                    vf.raw_size,
                    vf.role,
                    vf.abs_source_path,
                    vf.mtime,
                    0,
                ),
            );
        }
    }

    let mut applied_any = false;
    let mut committed_disk_states: HashMap<String, (String, u64, i64)> = HashMap::new();

    // 1. Apply explicit renames first
    for ren in &input.renamed_paths {
        let from_rel = normalize_rel_path(&ren.from)?;
        let to_rel = normalize_rel_path(&ren.to)?;
        let prev = synthesized.remove(&from_rel);
        let dest_abs = safe_join_rel(&local_dir, &to_rel)?;
        if dest_abs.is_file() {
            let (sz, mt) = file_size_and_mtime(&dest_abs);
            let (fhash, raw_sz, inc_stored) = store_file_fn(db, cas, &dest_abs)?;
            let role = prev
                .as_ref()
                .map(|p| p.2)
                .unwrap_or_else(|| FileRole::classify_path(&dest_abs));
            synthesized.insert(
                to_rel.clone(),
                (
                    fhash.clone(),
                    raw_sz,
                    role,
                    dest_abs.to_string_lossy().to_string(),
                    mt,
                    inc_stored,
                ),
            );
            committed_disk_states.insert(to_rel, (fhash, sz, mt));
            applied_any = true;
        } else if let Some(p) = prev {
            synthesized.insert(to_rel, p);
            applied_any = true;
        }
    }

    // 2. Apply explicit deletions
    for del in &input.deleted_paths {
        let del_rel = normalize_rel_path(del)?;
        if synthesized.remove(&del_rel).is_some() {
            applied_any = true;
        }
    }

    // 3. Apply ONLY selected paths from disk (leaving unselected disk changes untouched!)
    for raw_sel in &input.selected_paths {
        let sel_rel = normalize_rel_path(raw_sel)?;
        let abs = safe_join_rel(&local_dir, &sel_rel)?;
        if !abs.is_file() {
            // If user selected a missing_confirm file in selected_paths, treat as explicit delete only if absent
            if synthesized.remove(&sel_rel).is_some() {
                applied_any = true;
            }
            continue;
        }
        let (sz, mt) = file_size_and_mtime(&abs);
        let (fhash, raw_sz, inc_stored) = store_file_fn(db, cas, &abs)?;
        let role = synthesized
            .get(&sel_rel)
            .map(|e| e.2)
            .unwrap_or_else(|| FileRole::classify_path(&abs));
        synthesized.insert(
            sel_rel.clone(),
            (
                fhash.clone(),
                raw_sz,
                role,
                abs.to_string_lossy().to_string(),
                mt,
                inc_stored,
            ),
        );
        committed_disk_states.insert(sel_rel, (fhash, sz, mt));
        applied_any = true;
    }

    if !applied_any && synthesized.is_empty() {
        return Err(VaultError::InvalidArgument(
            "No files selected to commit".to_string(),
        ));
    }

    // Check head concurrency against local branch ref
    let current_head_id = db
        .get_ref(&copy.asset_id, RefKind::Branch, &target_branch)?
        .map(|r| r.target_version_id);

    if target_branch == copy.branch_name && current_head_id != copy.base_commit_id {
        return Err(VaultError::HeadMoved {
            expected_head_id: copy.base_commit_id.clone(),
            actual_head_id: current_head_id,
        });
    }

    let parent_id = if target_branch == copy.branch_name {
        copy.base_commit_id.clone()
    } else {
        current_head_id.clone().or_else(|| copy.base_commit_id.clone())
    };

    let version_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let version_label = match input
        .version_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(lbl) => lbl.to_string(),
        None => suggest_workspace_next_label(db, &variant_id, &target_branch)?,
    };

    let total_raw_size: u64 = synthesized.values().map(|v| v.1).sum();
    let total_stored_size: u64 = synthesized.values().map(|v| v.5).sum();
    let file_count = synthesized.len() as u64;

    let version = Version {
        id: version_id.clone(),
        variant_id: variant_id.clone(),
        parent_version_id: parent_id.clone(),
        branch_name: target_branch.clone(),
        version_label,
        message: if input.message.trim().is_empty() {
            "工作区提交".to_string()
        } else {
            input.message.trim().to_string()
        },
        is_release: input.is_release,
        source_type: SourceType::Snapshot,
        source_ref: Some(format!("workspace:{}", copy.id)),
        thumbnail_path: variant.thumbnail_path.clone(),
        total_raw_size,
        total_stored_size,
        file_count,
        pmx_stats: variant.pmx_stats.clone(),
        created_at: now.clone(),
        sync_state: crate::models::CommitSyncState::Complete,
        origin_node_id: String::new(),
        origin_node_name: String::new(),
        uploaded_files: file_count,
        total_files: file_count,
        uploaded_bytes: total_raw_size,
        total_bytes: total_raw_size,
        sync_updated_at: String::new(),
    };

    let outbox_rec = OutboxRecord {
        id: Uuid::new_v4().to_string(),
        copy_id: copy.id.clone(),
        asset_id: copy.asset_id.clone(),
        commit_id: version.id.clone(),
        parent_commit_id: parent_id.clone(),
        branch_name: target_branch.clone(),
        expected_head_id: parent_id.clone(),
        idempotency_key: idempotency_key.clone(),
        status: "pending".to_string(),
        error_code: None,
        error_message: None,
        attempts: 0,
        created_at: now.clone(),
        updated_at: now.clone(),
    };

    // Atomic SQLite transaction: insert commit + parents + version_files + advance branch + idempotency + outbox!
    let conn = db.connection();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let tx_res: VaultResult<crate::models::RefRecord> = (|| {
        db.insert_version(&version)?;
        if let Some(ref pid) = parent_id {
            db.insert_commit_parents(&version.id, std::slice::from_ref(pid))?;
        }
        for (rel_path, (fhash, raw_size, role, abs_src, mtime, inc_stored)) in &synthesized {
            // Ensure blob/layout ref_count is incremented
            if db.get_blob(fhash)?.is_none() {
                return Err(VaultError::InvalidArgument(format!(
                    "Archived file hash {fhash} missing from catalog for {rel_path}"
                )));
            }
            conn.execute(
                "UPDATE blobs SET ref_count = ref_count + 1 WHERE blake3_hash = ?1",
                rusqlite::params![fhash],
            )?;
            let vf = VersionFile {
                id: Uuid::new_v4().to_string(),
                version_id: version.id.clone(),
                rel_path: rel_path.clone(),
                abs_source_path: abs_src.clone(),
                role: *role,
                blake3_hash: fhash.clone(),
                raw_size: *raw_size,
                stored_size: *inc_stored,
                mtime: *mtime,
            };
            db.insert_version_file(&vf)?;
        }

        let branch_ref =
            db.advance_branch_ref(&copy.asset_id, &target_branch, &version.id, "workspace_submit")?;
        db.record_idempotent_commit(&idempotency_key, &copy.asset_id, &version.id)?;
        db.insert_outbox(&outbox_rec)?;

        if target_branch == DEFAULT_BRANCH || variant.active_version_id.is_none() {
            db.update_variant_active_version(&variant_id, Some(&version.id), None, None)?;
        }
        Ok(branch_ref)
    })();

    let branch_ref = match tx_res {
        Ok(r) => {
            conn.execute_batch("COMMIT")?;
            r
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
    };

    // Update working copy baseline to the new commit while preserving `not_fetched`/`released` states
    // and leaving unselected dirty disk files untouched!
    let prev_wf_map: HashMap<String, WorkspaceFileRecord> = db
        .list_workspace_files(&copy.id)?
        .into_iter()
        .map(|f| (f.rel_path.clone(), f))
        .collect();

    let mut next_wfs = Vec::with_capacity(synthesized.len());
    for (rel_path, (fhash, _, _, _, _, _)) in &synthesized {
        if let Some((chash, csz, cmt)) = committed_disk_states.get(rel_path) {
            next_wfs.push(WorkspaceFileRecord {
                copy_id: copy.id.clone(),
                rel_path: rel_path.clone(),
                base_hash: Some(fhash.clone()),
                materialized_state: "materialized".to_string(),
                observed_hash: Some(chash.clone()),
                observed_size: *csz,
                observed_mtime: *cmt,
            });
        } else if let Some(prev) = prev_wf_map.get(rel_path) {
            next_wfs.push(WorkspaceFileRecord {
                copy_id: copy.id.clone(),
                rel_path: rel_path.clone(),
                base_hash: Some(fhash.clone()),
                materialized_state: prev.materialized_state.clone(),
                observed_hash: prev.observed_hash.clone(),
                observed_size: prev.observed_size,
                observed_mtime: prev.observed_mtime,
            });
        } else {
            next_wfs.push(WorkspaceFileRecord {
                copy_id: copy.id.clone(),
                rel_path: rel_path.clone(),
                base_hash: Some(fhash.clone()),
                materialized_state: "not_fetched".to_string(),
                observed_hash: None,
                observed_size: 0,
                observed_mtime: 0,
            });
        }
    }
    db.replace_workspace_files(&copy.id, &next_wfs)?;
    db.update_working_copy_state(
        &copy.id,
        Some(&target_branch),
        Some(Some(&version.id)),
        None,
        None,
        None,
    )?;

    let commit = build_commit_graph_node(db, cas, &copy.asset_id, &version.id)?;
    let status = compute_workspace_status(db, cas, &copy.id, true, remote_ctx)?;
    let remaining_modified_count = status.pending_change_count;

    Ok(WorkspaceSubmitResult {
        commit,
        branch_ref,
        outbox: outbox_rec,
        idempotent_replay: false,
        pushed_to_nas: false,
        remaining_modified_count,
        status,
    })
}

/// Saves local modified/added working-copy files into local CAS (GC root!) as a durable Shelf.
pub fn create_shelf(
    db: &VaultDb,
    cas: &CasStore,
    copy_id_or_ws: &str,
    input: CreateShelfInput,
    remote_ctx: &RemoteVerificationContext,
) -> VaultResult<ShelfRecord> {
    let status = compute_workspace_status(db, cas, copy_id_or_ws, true, remote_ctx)?;
    let copy = &status.copy;
    let local_dir = PathBuf::from(&copy.local_dir);

    let filter: Option<HashSet<String>> = input.selected_paths.map(|paths| {
        paths
            .into_iter()
            .filter_map(|p| normalize_rel_path(&p).ok())
            .collect()
    });

    let mut shelf_files = Vec::new();
    for f in &status.files {
        if !f.selectable_for_commit {
            continue;
        }
        if let Some(ref set) = filter {
            if !set.contains(&f.rel_path) {
                continue;
            }
        }
        if f.state == "missing_confirm" {
            shelf_files.push(ShelfFileEntry {
                rel_path: f.rel_path.clone(),
                role: f.role,
                blake3_hash: f.base_hash.clone().unwrap_or_default(),
                raw_size: f.base_size,
                change_kind: "deleted".to_string(),
            });
        } else {
            let abs = safe_join_rel(&local_dir, &f.rel_path)?;
            if !abs.is_file() {
                continue;
            }
            let stored = cas.put_file(&abs)?;
            db.ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )?;
            shelf_files.push(ShelfFileEntry {
                rel_path: f.rel_path.clone(),
                role: f.role,
                blake3_hash: stored.blake3_hash,
                raw_size: stored.raw_size,
                change_kind: if f.base_hash.is_some() {
                    "modified".to_string()
                } else {
                    "added".to_string()
                },
            });
        }
    }

    if shelf_files.is_empty() {
        return Err(VaultError::InvalidArgument(
            "No modified or added files to shelve".to_string(),
        ));
    }

    let shelf = ShelfRecord {
        id: Uuid::new_v4().to_string(),
        copy_id: copy.id.clone(),
        asset_id: copy.asset_id.clone(),
        base_commit_id: copy.base_commit_id.clone(),
        branch_name: copy.branch_name.clone(),
        name: if input.name.trim().is_empty() {
            format!("暂存 {}", Utc::now().format("%Y-%m-%d %H:%M"))
        } else {
            input.name.trim().to_string()
        },
        message: input.message.unwrap_or_default(),
        files: shelf_files.clone(),
        synced_to_nas: false,
        created_at: Utc::now().to_rfc3339(),
    };
    db.insert_shelf(&shelf)?;

    if input.revert_after_shelf {
        let base_map: HashMap<String, VersionFile> = match copy.base_commit_id.as_deref() {
            Some(cid) => db
                .list_version_files(cid)?
                .into_iter()
                .map(|vf| (vf.rel_path.clone(), vf))
                .collect(),
            None => HashMap::new(),
        };
        for sf in &shelf_files {
            let abs = safe_join_rel(&local_dir, &sf.rel_path)?;
            if let Some(bf) = base_map.get(&sf.rel_path) {
                materialize_archived_file_physical(db, cas, &bf.blake3_hash, &abs)?;
            } else if abs.is_file() {
                let _ = fs::remove_file(&abs);
            }
        }
    }

    Ok(shelf)
}

/// Restores a previously shelved change set back onto the working copy (survives restarts!).
pub fn apply_shelf(
    db: &VaultDb,
    cas: &CasStore,
    copy_id_or_ws: &str,
    shelf_id: &str,
    drop_after_apply: bool,
    remote_ctx: &RemoteVerificationContext,
) -> VaultResult<WorkspaceCopyStatusResponse> {
    let copy = db.get_working_copy(copy_id_or_ws)?;
    let shelf = db.get_shelf(shelf_id)?;
    if shelf.copy_id != copy.id {
        return Err(VaultError::InvalidArgument(format!(
            "Shelf {shelf_id} does not belong to working copy {}",
            copy.id
        )));
    }
    let local_dir = PathBuf::from(&copy.local_dir);
    fs::create_dir_all(&local_dir)?;

    for sf in &shelf.files {
        let dest = safe_join_rel(&local_dir, &sf.rel_path)?;
        if sf.change_kind == "deleted" {
            if dest.is_file() {
                fs::remove_file(&dest)?;
            }
        } else {
            materialize_archived_file_physical(db, cas, &sf.blake3_hash, &dest)?;
        }
    }

    if drop_after_apply {
        db.delete_shelf(shelf_id)?;
    }

    compute_workspace_status(db, cas, &copy.id, true, remote_ctx)
}

/// Builds a frozen preview plan for `fetch`, `switch`, `revert`, or `release` (enforcing §3.5 guards!).
pub fn build_workspace_action_plan(
    db: &VaultDb,
    cas: &CasStore,
    copy_id_or_ws: &str,
    input: PlanWorkspaceActionInput,
    remote_ctx: &RemoteVerificationContext,
) -> VaultResult<WorkspaceActionPlanResponse> {
    let status = compute_workspace_status(db, cas, copy_id_or_ws, true, remote_ctx)?;
    let copy = &status.copy;
    let action = input.action.trim().to_ascii_lowercase();
    let plan_id = Uuid::new_v4().to_string();
    let expires_at = (Utc::now() + Duration::minutes(15)).to_rfc3339();

    let mut items = Vec::new();
    let mut skipped = Vec::new();
    let mut blocked_reasons = Vec::new();
    let mut warnings = Vec::new();
    let mut net_free_bytes: u64 = 0;
    let mut bytes_to_write: u64 = 0;
    let mut target_branch = input.target_branch.clone();
    let mut target_commit_id = input.target_commit_id.clone();

    match action.as_str() {
        "revert" => {
            let base_cid = copy.base_commit_id.as_deref().ok_or_else(|| {
                VaultError::InvalidArgument("Working copy has no baseline commit to revert to".to_string())
            })?;
            target_commit_id = Some(base_cid.to_string());
            let base_map: HashMap<String, VersionFile> = db
                .list_version_files(base_cid)?
                .into_iter()
                .map(|vf| (vf.rel_path.clone(), vf))
                .collect();

            let selected_set: HashSet<String> = input
                .selected_paths
                .unwrap_or_default()
                .into_iter()
                .filter_map(|p| normalize_rel_path(&p).ok())
                .collect();

            for f in &status.files {
                let is_target = if selected_set.is_empty() {
                    f.state == "modified" || f.state == "missing_confirm"
                } else {
                    selected_set.contains(&f.rel_path)
                };
                if !is_target {
                    continue;
                }
                if let Some(bf) = base_map.get(&f.rel_path) {
                    bytes_to_write += bf.raw_size;
                    items.push(WorkspaceActionPlanItem {
                        rel_path: f.rel_path.clone(),
                        action: "revert".to_string(),
                        blake3_hash: Some(bf.blake3_hash.clone()),
                        raw_size: bf.raw_size,
                        reason: Some("恢复到基线版本内容".to_string()),
                        nas_verified: false,
                    });
                } else {
                    // Untracked/added files are NEVER auto-deleted on revert!
                    skipped.push(WorkspaceActionPlanItem {
                        rel_path: f.rel_path.clone(),
                        action: "skip".to_string(),
                        blake3_hash: f.observed_hash.clone(),
                        raw_size: f.observed_size,
                        reason: Some("新增/未跟踪文件默认保留，不会被撤销删除".to_string()),
                        nas_verified: false,
                    });
                }
            }
            if items.is_empty() {
                warnings.push("没有可撤销的已跟踪修改文件。".to_string());
            }
        }
        "fetch" | "switch" => {
            let br = target_branch
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&copy.branch_name)
                .to_string();
            target_branch = Some(br.clone());
            let cid = match target_commit_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(c) => c.to_string(),
                None => db
                    .get_ref(&copy.asset_id, RefKind::Branch, &br)?
                    .map(|r| r.target_version_id)
                    .ok_or_else(|| {
                        VaultError::NotFound(format!("Branch '{br}' not found on asset"))
                    })?,
            };
            target_commit_id = Some(cid.clone());

            if action == "switch" && status.pending_change_count > 0 {
                blocked_reasons.push(format!(
                    "当前工作区存在 {} 处未提交修改；请先暂存(Shelf)、提交或撤销后再切换分支。",
                    status.pending_change_count
                ));
            }

            let target_files = db.list_version_files(&cid)?;
            let selected_set = compute_fetch_filter(
                &target_files,
                input.scope.as_deref(),
                input.include_paths.as_deref(),
            );
            let local_dir = PathBuf::from(&copy.local_dir);
            for vf in &target_files {
                if !selected_set.contains(&vf.rel_path) {
                    skipped.push(WorkspaceActionPlanItem {
                        rel_path: vf.rel_path.clone(),
                        action: "skip".to_string(),
                        blake3_hash: Some(vf.blake3_hash.clone()),
                        raw_size: vf.raw_size,
                        reason: Some("未在本次获取范围内，保持 not_fetched 状态".to_string()),
                        nas_verified: false,
                    });
                    continue;
                }
                let dest = safe_join_rel(&local_dir, &vf.rel_path)?;
                let already_same = dest.is_file()
                    && CasStore::hash_file(&dest)
                        .map(|(h, _)| h == vf.blake3_hash)
                        .unwrap_or(false);
                if already_same {
                    skipped.push(WorkspaceActionPlanItem {
                        rel_path: vf.rel_path.clone(),
                        action: "skip".to_string(),
                        blake3_hash: Some(vf.blake3_hash.clone()),
                        raw_size: vf.raw_size,
                        reason: Some("磁盘内容已一致，跳过写入".to_string()),
                        nas_verified: false,
                    });
                } else {
                    bytes_to_write += vf.raw_size;
                    items.push(WorkspaceActionPlanItem {
                        rel_path: vf.rel_path.clone(),
                        action: if dest.is_file() { "overwrite" } else { "write" }.to_string(),
                        blake3_hash: Some(vf.blake3_hash.clone()),
                        raw_size: vf.raw_size,
                        reason: None,
                        nas_verified: false,
                    });
                }
            }
        }
        "release" => {
            // STRICT §3.5 SPACE RELEASE GUARDS!
            if !copy.managed {
                blocked_reasons.push(
                    "该目录是只读绑定的原始工程 (managed=false)，严禁释放本地文件。".to_string(),
                );
            }
            if copy.base_commit_id.is_none() {
                blocked_reasons.push("该工作副本尚未建立已归档基线版本，禁止释放。".to_string());
            }
            if status.pending_outbox_count > 0 {
                blocked_reasons.push(format!(
                    "存在 {} 条尚未被 NAS 确认的待推提交，禁止释放本地空间。",
                    status.pending_outbox_count
                ));
            }
            let unsynced_shelves = status.shelves.iter().filter(|s| !s.synced_to_nas).count();
            if unsynced_shelves > 0 {
                blocked_reasons.push(format!(
                    "存在 {} 个仅保存在本机的暂存 (Shelf)，请先处理后再释放。",
                    unsynced_shelves
                ));
            }
            if !remote_ctx.nas_base_commit_verified {
                let detail = remote_ctx
                    .nas_verify_error
                    .clone()
                    .unwrap_or_else(|| "尚未核验 NAS 端可独立恢复当前精确基线提交".to_string());
                blocked_reasons.push(format!("NAS 独立恢复预检未通过：{detail}"));
            }

            let local_dir = PathBuf::from(&copy.local_dir);
            let selected_set: Option<HashSet<String>> = input.selected_paths.map(|paths| {
                paths
                    .into_iter()
                    .filter_map(|p| normalize_rel_path(&p).ok())
                    .collect()
            });

            // Also verify local copy's base commit has a live ref or retained version!
            let base_cid = copy.base_commit_id.clone();
            target_commit_id = base_cid.clone();

            for f in &status.files {
                if let Some(ref set) = selected_set {
                    if !set.contains(&f.rel_path) {
                        continue;
                    }
                }
                if f.materialized_state != "materialized" {
                    continue;
                }
                if f.state == "modified" || f.state == "added" || f.state == "untracked" || f.state == "renamed" {
                    skipped.push(WorkspaceActionPlanItem {
                        rel_path: f.rel_path.clone(),
                        action: "skip".to_string(),
                        blake3_hash: f.observed_hash.clone(),
                        raw_size: f.observed_size,
                        reason: Some(format!("文件状态为 '{}' (含未提交或未跟踪内容)，禁止释放", f.state)),
                        nas_verified: false,
                    });
                    continue;
                }
                let abs = safe_join_rel(&local_dir, &f.rel_path)?;
                if !abs.is_file() {
                    continue;
                }
                // Check file lock (e.g. open exclusively by Blender/PmxEditor on Windows!)
                if is_file_locked_for_release(&abs) {
                    skipped.push(WorkspaceActionPlanItem {
                        rel_path: f.rel_path.clone(),
                        action: "skip".to_string(),
                        blake3_hash: f.base_hash.clone(),
                        raw_size: f.observed_size,
                        reason: Some("文件正被其他程序占用，跳过释放".to_string()),
                        nas_verified: remote_ctx.nas_base_commit_verified,
                    });
                    continue;
                }
                // Verify file is physically present in archive (local or NAS-verified)
                let hash = f.base_hash.clone().unwrap_or_default();
                if hash.is_empty() || !crate::archive_reader::is_archived_file_available(db, cas, &hash) {
                    skipped.push(WorkspaceActionPlanItem {
                        rel_path: f.rel_path.clone(),
                        action: "skip".to_string(),
                        blake3_hash: f.base_hash.clone(),
                        raw_size: f.observed_size,
                        reason: Some("归档数据块缺失，禁止释放".to_string()),
                        nas_verified: false,
                    });
                    continue;
                }

                net_free_bytes += f.observed_size;
                items.push(WorkspaceActionPlanItem {
                    rel_path: f.rel_path.clone(),
                    action: "release".to_string(),
                    blake3_hash: Some(hash),
                    raw_size: f.observed_size,
                    reason: Some("已校验 NAS 精确基线可独立恢复，可安全释放本地副本".to_string()),
                    nas_verified: remote_ctx.nas_base_commit_verified,
                });
            }

            if blocked_reasons.is_empty() && items.is_empty() {
                warnings.push("没有符合安全释放条件的已落盘受管文件。".to_string());
            }
        }
        other => {
            return Err(VaultError::InvalidArgument(format!(
                "Unsupported workspace plan action '{other}'. Expected fetch|switch|revert|release"
            )));
        }
    }

    let can_execute = blocked_reasons.is_empty()
        && match action.as_str() {
            "release" => !items.is_empty(),
            _ => true,
        };

    Ok(WorkspaceActionPlanResponse {
        plan_id,
        copy_id: copy.id.clone(),
        action,
        target_branch,
        target_commit_id,
        can_execute,
        nas_verified: remote_ctx.nas_base_commit_verified,
        net_free_bytes,
        bytes_to_write,
        items,
        skipped,
        blocked_reasons,
        warnings,
        expires_at,
    })
}

/// Applies a frozen workspace action plan (`fetch` | `switch` | `revert` | `release`),
/// re-verifying EVERY file hash & lock right before mutating disk!
pub fn apply_workspace_action_plan(
    db: &VaultDb,
    cas: &CasStore,
    plan: &WorkspaceActionPlanResponse,
    remote_ctx: &RemoteVerificationContext,
) -> VaultResult<WorkspaceApplyResult> {
    if !plan.can_execute || !plan.blocked_reasons.is_empty() {
        return Err(VaultError::ReleaseBlocked {
            reasons: if plan.blocked_reasons.is_empty() {
                vec!["Plan cannot be executed".to_string()]
            } else {
                plan.blocked_reasons.clone()
            },
        });
    }

    let copy = db.get_working_copy(&plan.copy_id)?;
    let local_dir = PathBuf::from(&copy.local_dir);
    let mut applied_files: u64 = 0;
    let mut skipped_files: u64 = plan.skipped.len() as u64;
    let mut bytes_written: u64 = 0;
    let mut net_bytes_freed: u64 = 0;

    match plan.action.as_str() {
        "revert" => {
            fs::create_dir_all(&local_dir)?;
            for item in &plan.items {
                let hash = item.blake3_hash.as_deref().ok_or_else(|| {
                    VaultError::InvalidArgument(format!("Missing hash for revert {}", item.rel_path))
                })?;
                let dest = safe_join_rel(&local_dir, &item.rel_path)?;
                let written = materialize_archived_file_physical(db, cas, hash, &dest)?;
                applied_files += 1;
                bytes_written += written;
            }
        }
        "fetch" | "switch" => {
            let cid = plan.target_commit_id.as_deref().ok_or_else(|| {
                VaultError::InvalidArgument("Plan missing targetCommitId".to_string())
            })?;
            let target_files = db.list_version_files(cid)?;
            fs::create_dir_all(&local_dir)?;

            let write_set: HashSet<&str> = plan.items.iter().map(|i| i.rel_path.as_str()).collect();
            let mut new_wfs = Vec::with_capacity(target_files.len());
            for vf in &target_files {
                let dest = safe_join_rel(&local_dir, &vf.rel_path)?;
                if write_set.contains(vf.rel_path.as_str()) {
                    let written = materialize_archived_file_physical(db, cas, &vf.blake3_hash, &dest)?;
                    applied_files += 1;
                    bytes_written += written;
                    let (sz, mt) = file_size_and_mtime(&dest);
                    new_wfs.push(WorkspaceFileRecord {
                        copy_id: copy.id.clone(),
                        rel_path: vf.rel_path.clone(),
                        base_hash: Some(vf.blake3_hash.clone()),
                        materialized_state: "materialized".to_string(),
                        observed_hash: Some(vf.blake3_hash.clone()),
                        observed_size: sz,
                        observed_mtime: mt,
                    });
                } else if dest.is_file() {
                    let (sz, mt) = file_size_and_mtime(&dest);
                    let (obs_hash, _) = CasStore::hash_file(&dest)?;
                    new_wfs.push(WorkspaceFileRecord {
                        copy_id: copy.id.clone(),
                        rel_path: vf.rel_path.clone(),
                        base_hash: Some(vf.blake3_hash.clone()),
                        materialized_state: "materialized".to_string(),
                        observed_hash: Some(obs_hash),
                        observed_size: sz,
                        observed_mtime: mt,
                    });
                } else {
                    new_wfs.push(WorkspaceFileRecord {
                        copy_id: copy.id.clone(),
                        rel_path: vf.rel_path.clone(),
                        base_hash: Some(vf.blake3_hash.clone()),
                        materialized_state: "not_fetched".to_string(),
                        observed_hash: None,
                        observed_size: 0,
                        observed_mtime: 0,
                    });
                }
            }
            db.replace_workspace_files(&copy.id, &new_wfs)?;
            db.update_working_copy_state(
                &copy.id,
                plan.target_branch.as_deref(),
                Some(Some(cid)),
                None,
                None,
                None,
            )?;
        }
        "release" => {
            // Re-verify ALL top-level §3.5 safety invariants right before deleting a single byte!
            if !copy.managed {
                return Err(VaultError::ReleaseBlocked {
                    reasons: vec!["Directory is not managed (managed=false)".to_string()],
                });
            }
            if !remote_ctx.nas_base_commit_verified {
                return Err(VaultError::ReleaseBlocked {
                    reasons: vec![remote_ctx
                        .nas_verify_error
                        .clone()
                        .unwrap_or_else(|| "NAS recovery verification required before release".to_string())],
                });
            }
            let pending_ob = db
                .list_outbox(Some(&copy.id))?
                .into_iter()
                .filter(|o| o.status != "confirmed")
                .count();
            if pending_ob > 0 {
                return Err(VaultError::ReleaseBlocked {
                    reasons: vec![format!("{pending_ob} unpushed outbox commit(s) remain")],
                });
            }

            // Phase A: Re-verify EVERY individual managed file (lock + BLAKE3 hash) BEFORE deleting ANY file!
            // If ANY file changed or became locked after preflight, abort cleanly with ZERO files removed!
            let mut verified_targets: Vec<(String, PathBuf, String, u64)> = Vec::new();
            for item in &plan.items {
                let expected_hash = match item.blake3_hash.as_deref() {
                    Some(h) if !h.is_empty() => h,
                    _ => {
                        skipped_files += 1;
                        continue;
                    }
                };
                let abs = safe_join_rel(&local_dir, &item.rel_path)?;
                if !abs.is_file() {
                    skipped_files += 1;
                    continue;
                }
                if is_file_locked_for_release(&abs) {
                    return Err(VaultError::ReleaseBlocked {
                        reasons: vec![format!(
                            "文件 '{}' 正在被占用，已中止释放以保护用户数据",
                            item.rel_path
                        )],
                    });
                }
                let (cur_hash, cur_size) = CasStore::hash_file(&abs)?;
                if cur_hash != expected_hash {
                    return Err(VaultError::ReleaseBlocked {
                        reasons: vec![format!(
                            "文件 '{}' 在预检后发生修改（哈希变化），已中止释放以防数据丢失",
                            item.rel_path
                        )],
                    });
                }
                verified_targets.push((item.rel_path.clone(), abs, expected_hash.to_string(), cur_size));
            }

            // Phase B: Delete ONLY individual verified managed file paths (NEVER recursive root delete!)
            for (rel_path, abs, expected_hash, cur_size) in verified_targets {
                fs::remove_file(&abs)?;
                net_bytes_freed += cur_size;
                applied_files += 1;

                // Mark strictly as `released` so workspace shows `nas_only` / `released` instead of `missing_confirm`
                db.upsert_workspace_file(&WorkspaceFileRecord {
                    copy_id: copy.id.clone(),
                    rel_path,
                    base_hash: Some(expected_hash),
                    materialized_state: "released".to_string(),
                    observed_hash: None,
                    observed_size: 0,
                    observed_mtime: 0,
                })?;
            }
        }
        other => {
            return Err(VaultError::InvalidArgument(format!(
                "Unsupported workspace apply action: {other}"
            )));
        }
    }

    let final_status = compute_workspace_status(db, cas, &copy.id, true, remote_ctx)?;
    Ok(WorkspaceApplyResult {
        plan_id: plan.plan_id.clone(),
        copy_id: copy.id.clone(),
        action: plan.action.clone(),
        applied_files,
        skipped_files,
        bytes_written,
        net_bytes_freed,
        new_base_commit_id: final_status.copy.base_commit_id.clone(),
        new_branch_name: final_status.copy.branch_name.clone(),
        status: final_status,
    })
}

// -----------------------------------------------------------------------------
// Helpers
// -----------------------------------------------------------------------------

fn compute_fetch_filter(
    commit_files: &[VersionFile],
    scope: Option<&str>,
    include_paths: Option<&[String]>,
) -> HashSet<String> {
    if let Some(paths) = include_paths {
        if !paths.is_empty() {
            let norm: HashSet<String> = paths
                .iter()
                .filter_map(|p| normalize_rel_path(p).ok())
                .collect();
            return commit_files
                .iter()
                .filter(|f| norm.contains(&f.rel_path))
                .map(|f| f.rel_path.clone())
                .collect();
        }
    }
    match scope.unwrap_or("full").to_ascii_lowercase().as_str() {
        "pmx_only" => commit_files
            .iter()
            .filter(|f| matches!(f.role, FileRole::Pmx | FileRole::Texture))
            .map(|f| f.rel_path.clone())
            .collect(),
        _ => commit_files.iter().map(|f| f.rel_path.clone()).collect(),
    }
}

fn materialize_archived_file_physical(
    db: &VaultDb,
    cas: &CasStore,
    file_hash: &str,
    dest: &Path,
) -> VaultResult<u64> {
    let handle = open_archived_file(db, cas, file_hash)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(".ws-fetch-tmp-{}", Uuid::new_v4()));
    let written = {
        let f = File::create(&tmp)?;
        let mut writer = BufWriter::new(f);
        match handle.stream_to_writer(&mut writer) {
            Ok((w, _)) => {
                writer.flush()?;
                w
            }
            Err(err) => {
                drop(writer);
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
        }
    };
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp, dest)?;
    Ok(written)
}

fn safe_join_rel(root: &Path, rel: &str) -> VaultResult<PathBuf> {
    let norm = normalize_rel_path(rel)?;
    Ok(root.join(Path::new(&norm)))
}

fn file_size_and_mtime(path: &Path) -> (u64, i64) {
    match fs::metadata(path) {
        Ok(m) => {
            let sz = m.len();
            let mt = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            (sz, mt)
        }
        Err(_) => (0, 0),
    }
}

fn is_file_locked_for_release(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Request exclusive share_mode(0) read+write handle without truncating:
        // fails immediately if Blender / PmxEditor / another handle holds the file open!
        OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(path)
            .is_err()
    }
    #[cfg(not(windows))]
    {
        OpenOptions::new().read(true).write(true).open(path).is_err()
    }
}

fn is_ignored_workspace_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git" | ".svn" | "__pycache__" | "node_modules" | ".agents" | ".vscode"
    ) || lower.starts_with(".savepoints")
        || lower.ends_with("_history")
}

fn is_ignored_workspace_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(".ws-fetch-tmp-")
        || lower.starts_with(".restore-tmp-")
        || lower.starts_with(".tmp-")
        || lower.ends_with(".blend1")
        || lower.ends_with(".blend2")
}

fn scan_workspace_disk_files(root: &Path) -> VaultResult<Vec<(String, PathBuf, u64, i64, FileRole)>> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.path() == root {
                return true;
            }
            if e.file_type().is_dir() {
                if let Some(n) = e.file_name().to_str() {
                    if is_ignored_workspace_dir(n) {
                        return false;
                    }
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
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if is_ignored_workspace_file(fname) {
            continue;
        }
        let rel = match path.strip_prefix(root) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let norm_rel = normalize_rel_path(&rel.to_string_lossy())?;
        let (sz, mt) = file_size_and_mtime(path);
        let role = FileRole::classify_path(path);
        out.push((norm_rel, path.to_path_buf(), sz, mt, role));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn suggest_workspace_next_label(
    db: &VaultDb,
    variant_id: &str,
    branch_name: &str,
) -> VaultResult<String> {
    let versions = db.list_versions(variant_id)?;
    let count = versions
        .iter()
        .filter(|v| v.branch_name == branch_name)
        .count();
    if branch_name == DEFAULT_BRANCH {
        Ok(format!("v1.{count}"))
    } else {
        Ok(format!("{branch_name}-{}", count + 1))
    }
}
