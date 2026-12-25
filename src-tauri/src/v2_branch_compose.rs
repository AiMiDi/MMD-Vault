use crate::api_types::MarkShadowSyncedRequest;
use crate::python_bridge::{
    parse_assemble_prune_summary, parse_consistency_report, run_python_assemble_blend,
};
use crate::service::ApiError;
use crate::v2_assemblies::{
    assemble_pmx_from_slot_docs_with_recipe, blender_available_on_host,
    build_effective_blender_recipe, check_exact_restore_eligible, collect_merged_author_doc_files,
    collect_slot_textures, effective_include_doc_files,
    extract_slot_override_from_params_and_recipe, load_pmx_exact_restore_manifest,
    resolve_assembly_v2, resolve_strip_base_materials_for_doc, sanitize_zip_segment,
    validate_and_resolve_hooks_dir, validate_recipe_hooks_only,
    validate_recipe_reference_blend_path, AssemblySlotInput, LoadedPmxSlotForCompose,
    ResolveAssemblyRequest,
};
use crate::v2_parts::{extract_part_v2, ExtractPartRequest};
use chrono::Utc;
use scanner_pmx::pmx::normalize_pmx_rel_path;
use scanner_pmx::pmx_codec::parse_full_pmx_bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use tempfile::TempDir;
use uuid::Uuid;
use vault_core::{
    is_author_doc_rel_path, v2_engine::build_commit_graph_node, AppSettings,
    AssemblyConsistencyReport, AssemblyRecipeV1, AssemblySlotRecord, BranchComposeMode,
    BranchCompositionRecord, BranchCompositionSlotInput, BranchCompositionSlotRecord,
    BranchCompositionSlotSummary, BranchCompositionSummary, BranchDriftStatus, BranchRole,
    BranchSlotSourceKind, BranchSlotTrackingMode, BranchSyncConflictItem, BranchSyncFileChange,
    BranchSyncPreviewResponse, BranchSyncResult, CommitEntrySource, DependencyRecord,
    DependentBranchSummary, FileRole, PmxQuickStats, PropagateSyncItemOutcome,
    PropagateSyncResponse, RefKind, SlotAssemblyOverride, SynthesizedCommitEntry,
    UpsertBranchCompositionInput, VaultEngine, VersionFile,
};

const MAX_CASCADE_DEPTH: usize = 8;

fn default_true() -> bool {
    true
}

fn default_main_branch() -> String {
    vault_core::DEFAULT_BRANCH.to_string()
}

// -----------------------------------------------------------------------------
// HTTP / Tauri DTOs for Branch Compositions & Propagation
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchCompositionsListResponse {
    pub compositions: Vec<BranchCompositionSummary>,
    pub dependents: Vec<DependentBranchSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertBranchCompositionResponse {
    #[serde(flatten)]
    pub composition: BranchCompositionSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_sync: Option<BranchSyncResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBranchCompositionResponse {
    pub deleted: bool,
    pub asset_id: String,
    pub composition_id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewBranchSyncRequest {
    pub override_compose_mode: Option<BranchComposeMode>,
    #[serde(default)]
    pub override_recipe: Option<AssemblyRecipeV1>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteBranchSyncRequest {
    #[serde(default)]
    pub resolutions: HashMap<String, String>,
    pub override_compose_mode: Option<BranchComposeMode>,
    #[serde(default)]
    pub override_recipe: Option<AssemblyRecipeV1>,
    pub message: Option<String>,
    pub version_label: Option<String>,
    pub allow_texture_rewrite: Option<bool>,
    #[serde(default = "default_true")]
    pub cascade_auto_sync: bool,
}

impl Default for ExecuteBranchSyncRequest {
    fn default() -> Self {
        Self {
            resolutions: HashMap::new(),
            override_compose_mode: None,
            override_recipe: None,
            message: None,
            version_label: None,
            allow_texture_rewrite: None,
            cascade_auto_sync: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSyncPreviewHttpResponse {
    #[serde(flatten)]
    pub inner: BranchSyncPreviewResponse,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_recipe: Option<AssemblyRecipeV1>,
    #[serde(default)]
    pub exact_restore_eligible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSyncResultHttpResponse {
    #[serde(flatten)]
    pub inner: BranchSyncResult,
    #[serde(default)]
    pub exact_restore_attempted: bool,
    #[serde(default)]
    pub exact_restore_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_blake3: Option<String>,
    #[serde(default)]
    pub fallback_to_free_compose: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    #[serde(default)]
    pub preserved_extra_assets: Vec<String>,
    #[serde(default)]
    pub preserved_doc_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consistency_report: Option<AssemblyConsistencyReport>,
}

impl BranchSyncResultHttpResponse {
    fn plain(inner: BranchSyncResult) -> Self {
        Self {
            inner,
            exact_restore_attempted: false,
            exact_restore_verified: false,
            source_blake3: None,
            output_blake3: None,
            fallback_to_free_compose: false,
            fallback_reason: None,
            preserved_extra_assets: Vec::new(),
            preserved_doc_files: Vec::new(),
            consistency_report: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropagateBranchSyncRequest {
    #[serde(default = "default_main_branch")]
    pub base_branch_name: String,
    pub composition_ids: Option<Vec<String>>,
    #[serde(default)]
    pub only_auto_sync: bool,
    #[serde(default = "default_true")]
    pub allow_texture_rewrite: bool,
    pub message: Option<String>,
}

impl Default for PropagateBranchSyncRequest {
    fn default() -> Self {
        Self {
            base_branch_name: default_main_branch(),
            composition_ids: None,
            only_auto_sync: false,
            allow_texture_rewrite: true,
            message: None,
        }
    }
}

// -----------------------------------------------------------------------------
// Internal Resolution Types
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct ResolvedSlot {
    record: BranchCompositionSlotRecord,
    summary: BranchCompositionSlotSummary,
    resolved_commit_id: Option<String>,
    resolved_asset_id: Option<String>,
    files: Vec<VersionFile>,
}

struct SyncContext {
    comp: BranchCompositionRecord,
    branch_head_id: Option<String>,
    base_head_id: Option<String>,
    base_head_label: Option<String>,
    old_base_commit_id: Option<String>,
    old_base_label: Option<String>,
    resolved_slots: Vec<ResolvedSlot>,
    new_base_map: BTreeMap<String, VersionFile>,
    /// Files that should be treated as deliberate branch-local overlays (preserving edits/additions).
    local_overlay_paths: BTreeMap<String, VersionFile>,
    /// Conflicts between `old_base -> new_base` and `old_base -> branch_overlay`.
    conflicts: Vec<BranchSyncConflictItem>,
    /// File changes preview list.
    file_changes: Vec<BranchSyncFileChange>,
    unchanged_count: u64,
    effective_compose_mode: BranchComposeMode,
    effective_recipe: Option<AssemblyRecipeV1>,
    exact_restore_eligible: bool,
    can_sync: bool,
    requires_desktop_rebuild: bool,
    blend_needs_desktop_warning: bool,
    drift_status: BranchDriftStatus,
    warnings: Vec<String>,
    pmx_compatibility: Option<Value>,
}

fn collect_all_files_ci(files: &[VersionFile], pmx_rel: &str) -> HashMap<String, VersionFile> {
    let pmx_parent = Path::new(pmx_rel)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .filter(|s| !s.is_empty() && s != ".")
        .unwrap_or_default();
    let mut map = HashMap::new();
    for f in files {
        let norm = normalize_pmx_rel_path(&f.rel_path);
        map.insert(norm.to_ascii_lowercase(), f.clone());
        if !pmx_parent.is_empty() {
            let prefix = format!("{pmx_parent}/");
            if let Some(stripped) = norm.strip_prefix(&prefix) {
                map.insert(stripped.to_ascii_lowercase(), f.clone());
            }
        }
    }
    map
}

fn is_slot_internal_manifest(rel_path: &str) -> bool {
    rel_path.eq_ignore_ascii_case("part_manifest.json")
        || rel_path.eq_ignore_ascii_case("pmx_exact_restore_manifest.json")
}

fn norm_rel_ci(rel: &str) -> String {
    normalize_pmx_rel_path(rel).to_ascii_lowercase()
}

fn prefix_pmx_parent(pmx_parent: &str, rel_path: &str) -> String {
    let norm = normalize_pmx_rel_path(rel_path);
    if pmx_parent.is_empty() {
        norm
    } else {
        normalize_pmx_rel_path(&format!("{pmx_parent}/{norm}"))
    }
}

fn upsert_entry_ci(
    entry_map: &mut BTreeMap<String, SynthesizedCommitEntry>,
    entry: SynthesizedCommitEntry,
) {
    let ci = norm_rel_ci(&entry.rel_path);
    let stale_keys: Vec<String> = entry_map
        .keys()
        .filter(|k| *k != &entry.rel_path && norm_rel_ci(k) == ci)
        .cloned()
        .collect();
    for ek in stale_keys {
        entry_map.remove(&ek);
    }
    entry_map.insert(entry.rel_path.clone(), entry);
}

fn has_entry_ci(entry_map: &BTreeMap<String, SynthesizedCommitEntry>, rel_path: &str) -> bool {
    let ci = norm_rel_ci(rel_path);
    entry_map.keys().any(|k| norm_rel_ci(k) == ci)
}

fn files_to_map(files: &[VersionFile]) -> BTreeMap<String, VersionFile> {
    let mut map = BTreeMap::new();
    for f in files {
        map.insert(f.rel_path.clone(), f.clone());
    }
    map
}

fn build_ci_lookup(map: &BTreeMap<String, VersionFile>) -> HashMap<String, &VersionFile> {
    map.values()
        .map(|vf| (norm_rel_ci(&vf.rel_path), vf))
        .collect()
}

fn read_report_string_set(report: Option<&Value>, key: &str) -> HashSet<String> {
    report
        .and_then(|v| v.get(key))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(norm_rel_ci)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_pmx_stats_from_quick(stats: &scanner_pmx::pmx::PmxQuickStats) -> PmxQuickStats {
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

fn set_version_pmx_stats(
    engine: &VaultEngine,
    version_id: &str,
    stats: &PmxQuickStats,
) -> Result<(), ApiError> {
    let json_str = serde_json::to_string(stats).map_err(|e| ApiError::internal(e.to_string()))?;
    engine
        .db()
        .connection()
        .execute(
            "UPDATE versions SET pmx_stats_json = ?1 WHERE id = ?2",
            [json_str.as_str(), version_id],
        )
        .map_err(|e| ApiError::internal(format!("Failed to update commit pmx_stats: {e}")))?;
    Ok(())
}

fn resolve_strip_base_materials(
    base_doc: &scanner_pmx::pmx_codec::FullPmxDocument,
    specs: &[String],
) -> Vec<usize> {
    resolve_strip_base_materials_for_doc(base_doc, specs)
}

fn select_primary_pmx<'a>(files: &'a [VersionFile]) -> Option<&'a VersionFile> {
    let mut pmxs: Vec<&VersionFile> = files.iter().filter(|f| f.role == FileRole::Pmx).collect();
    if pmxs.is_empty() {
        return None;
    }
    pmxs.sort_by_key(|f| {
        let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
        (if is_lite { 0 } else { 1 }, f.raw_size)
    });
    pmxs.last().copied()
}

fn select_primary_blend<'a>(files: &'a [VersionFile]) -> Option<&'a VersionFile> {
    files
        .iter()
        .filter(|f| f.role == FileRole::Blend)
        .max_by_key(|f| f.raw_size)
}

fn compute_last_synced_slot_commits(
    engine: &VaultEngine,
    last_synced_branch_commit_id: Option<&str>,
) -> (HashMap<(String, i64), String>, HashMap<String, String>) {
    let mut by_slot_ord = HashMap::new();
    let mut by_asset = HashMap::new();
    let Some(cid) = last_synced_branch_commit_id else {
        return (by_slot_ord, by_asset);
    };
    if let Ok(rows) = engine.db().list_assembly_slots(cid) {
        for r in rows {
            by_slot_ord.insert((r.slot.to_ascii_lowercase(), r.ordinal), r.target_commit_id.clone());
            by_asset
                .entry(r.target_asset_id)
                .or_insert(r.target_commit_id);
        }
    }
    if let Ok(deps) = engine.db().list_commit_dependencies(cid) {
        for d in deps {
            if d.role == "part_slot" || d.role.starts_with("slot:") {
                by_asset
                    .entry(d.target_asset_id)
                    .or_insert(d.target_commit_id);
            }
        }
    }
    (by_slot_ord, by_asset)
}

fn build_sync_context(
    engine: &VaultEngine,
    settings: &AppSettings,
    comp_id: &str,
    override_compose_mode: Option<BranchComposeMode>,
    override_recipe: Option<&AssemblyRecipeV1>,
) -> Result<SyncContext, ApiError> {
    let (comp, slot_records) = engine
        .get_branch_composition(comp_id)?
        .ok_or_else(|| ApiError::not_found(format!("Branch composition not found: {comp_id}")))?;
    let effective_recipe: Option<AssemblyRecipeV1> =
        override_recipe.cloned().or_else(|| comp.recipe.clone());

    let mut warnings = Vec::new();
    let branch_head_id = engine
        .db()
        .get_ref(&comp.asset_id, RefKind::Branch, &comp.branch_name)?
        .map(|r| r.target_version_id);
    let base_head_ref = engine
        .db()
        .get_ref(&comp.base_asset_id, RefKind::Branch, &comp.base_branch_name)?;
    let base_head_id = base_head_ref.map(|r| r.target_version_id);
    let base_head_label = base_head_id
        .as_deref()
        .and_then(|cid| engine.db().get_version(cid).ok())
        .map(|v| v.version_label);

    let old_base_commit_id = comp.last_synced_base_commit_id.clone();
    let old_base_label = old_base_commit_id
        .as_deref()
        .and_then(|cid| engine.db().get_version(cid).ok())
        .map(|v| v.version_label);

    let old_base_files = old_base_commit_id
        .as_deref()
        .and_then(|cid| engine.db().list_version_files(cid).ok())
        .unwrap_or_default();
    let new_base_files = base_head_id
        .as_deref()
        .and_then(|cid| engine.db().list_version_files(cid).ok())
        .unwrap_or_default();
    let branch_files = branch_head_id
        .as_deref()
        .and_then(|cid| engine.db().list_version_files(cid).ok())
        .unwrap_or_default();

    let last_synced_branch_files = comp
        .last_synced_branch_commit_id
        .as_deref()
        .and_then(|cid| engine.db().list_version_files(cid).ok())
        .unwrap_or_default();
    let last_synced_branch_ci: HashMap<String, String> = last_synced_branch_files
        .iter()
        .map(|f| (norm_rel_ci(&f.rel_path), f.blake3_hash.clone()))
        .collect();

    let old_base_map = files_to_map(&old_base_files);
    let new_base_map = files_to_map(&new_base_files);
    let branch_map = files_to_map(&branch_files);

    let (prev_slot_by_ord, prev_slot_by_asset) =
        compute_last_synced_slot_commits(engine, comp.last_synced_branch_commit_id.as_deref());

    // Collect hashes of files previously placed by part slots so they aren't misread as manual edits.
    let mut prev_slot_file_hashes: HashMap<String, HashSet<String>> = HashMap::new();
    for prev_cid in prev_slot_by_ord
        .values()
        .chain(prev_slot_by_asset.values())
    {
        if let Ok(pfiles) = engine.db().list_version_files(prev_cid) {
            for pf in pfiles {
                prev_slot_file_hashes
                    .entry(norm_rel_ci(&pf.rel_path))
                    .or_default()
                    .insert(pf.blake3_hash);
            }
        }
    }
    let prev_generated_paths =
        read_report_string_set(comp.last_sync_report.as_ref(), "generatedPaths");

    let mut resolved_slots = Vec::with_capacity(slot_records.len());
    let mut any_slot_outdated = false;
    let mut any_slot_missing = false;
    let mut slot_has_blend = false;
    let mut slot_pmx_inputs: Vec<AssemblySlotInput> = Vec::new();
    let mut explicit_overlay_paths_ci: HashSet<String> = HashSet::new();

    for sr in &slot_records {
        let mut target_asset_id = sr.target_asset_id.clone();
        let mut target_branch_name = sr
            .target_branch_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some("main".to_string()));
        let mut missing = false;
        let mut resolved_commit_id: Option<String> = None;
        let mut target_asset_name: Option<String> = None;
        let mut current_head_label: Option<String> = None;
        let mut files: Vec<VersionFile> = Vec::new();

        let last_synced_commit_id = prev_slot_by_ord
            .get(&(sr.slot.to_ascii_lowercase(), sr.ordinal))
            .cloned()
            .or_else(|| {
                target_asset_id
                    .as_deref()
                    .and_then(|aid| prev_slot_by_asset.get(aid).cloned())
            })
            .or_else(|| sr.pinned_commit_id.clone());

        match sr.source_kind {
            BranchSlotSourceKind::BranchOverlay => {
                for p in &sr.overlay_paths {
                    explicit_overlay_paths_ci.insert(norm_rel_ci(p));
                }
            }
            BranchSlotSourceKind::PartOccurrence => {
                if let Some(ref occ_id) = sr.part_occurrence_id {
                    match engine.db().get_part_wardrobe_item(occ_id) {
                        Ok(item) => {
                            if let Some(part_aid) = item.part_asset_id {
                                target_asset_id = Some(part_aid);
                            } else if sr.enabled {
                                missing = true;
                                warnings.push(format!(
                                    "槽位 '{}' 的 L1 部件 '{}' 尚未提取为 L2 部件资产；请启用 autoExtractL1 或先在衣橱中提取。",
                                    sr.slot, item.display_name
                                ));
                            }
                        }
                        Err(_) if sr.enabled => {
                            missing = true;
                            warnings.push(format!(
                                "槽位 '{}' 引用的 L1 部件记录 ({occ_id}) 不存在。",
                                sr.slot
                            ));
                        }
                        Err(_) => {}
                    }
                } else if sr.enabled {
                    missing = true;
                    warnings.push(format!("槽位 '{}' 缺少 partOccurrenceId。", sr.slot));
                }
            }
            BranchSlotSourceKind::PartAsset => {}
        }

        if sr.source_kind != BranchSlotSourceKind::BranchOverlay {
            if let Some(ref aid) = target_asset_id {
                if let Ok(asset) = engine.db().get_asset_record(aid) {
                    target_asset_name = Some(asset.name.clone());
                    let br = target_branch_name
                        .as_deref()
                        .unwrap_or(vault_core::DEFAULT_BRANCH);
                    let cid = match sr.tracking_mode {
                        BranchSlotTrackingMode::PinnedCommit => sr.pinned_commit_id.clone(),
                        BranchSlotTrackingMode::FollowBranch => engine
                            .db()
                            .get_ref(&asset.id, RefKind::Branch, br)
                            .ok()
                            .flatten()
                            .map(|r| r.target_version_id)
                            .or_else(|| sr.pinned_commit_id.clone()),
                    };
                    if let Some(c) = cid {
                        if let Ok(ver) = engine.db().get_version(&c) {
                            current_head_label = Some(ver.version_label);
                            resolved_commit_id = Some(c.clone());
                            if let Ok(sfiles) = engine.db().list_version_files(&c) {
                                if sr.enabled && sfiles.iter().any(|f| f.role == FileRole::Blend) {
                                    slot_has_blend = true;
                                }
                                if sr.enabled && sfiles.iter().any(|f| f.role == FileRole::Pmx) {
                                    slot_pmx_inputs.push(AssemblySlotInput {
                                        slot: sr.slot.clone(),
                                        asset_id: asset.id.clone(),
                                        commit_id: c.clone(),
                                        asset_name: Some(asset.name.clone()),
                                        version_label: current_head_label.clone(),
                                        character_name: asset.character_name.clone(),
                                        level: Some("L2".to_string()),
                                        occurrence_id: None,
                                        part_asset_id: None,
                                        parameters: None,
                                    });
                                }
                                files = sfiles;
                            }
                        } else if sr.enabled {
                            missing = true;
                        }
                    } else if sr.enabled {
                        missing = true;
                    }
                    target_asset_id = Some(asset.id);
                    target_branch_name = Some(br.to_string());
                } else if sr.enabled {
                    missing = true;
                    warnings.push(format!("槽位 '{}' 引用的部件资产 ({aid}) 已缺失。", sr.slot));
                }
            } else if sr.enabled && sr.source_kind == BranchSlotSourceKind::PartAsset {
                missing = true;
                warnings.push(format!("槽位 '{}' 缺少 targetAssetId。", sr.slot));
            }
        }

        let outdated = sr.enabled
            && sr.source_kind != BranchSlotSourceKind::BranchOverlay
            && resolved_commit_id.is_some()
            && resolved_commit_id != last_synced_commit_id;
        if outdated {
            any_slot_outdated = true;
        }
        if missing && sr.enabled {
            any_slot_missing = true;
        }

        let summary = BranchCompositionSlotSummary {
            id: sr.id.clone(),
            slot: sr.slot.clone(),
            ordinal: sr.ordinal,
            source_kind: sr.source_kind,
            target_asset_id: target_asset_id.clone(),
            target_asset_name,
            target_branch_name,
            tracking_mode: sr.tracking_mode,
            pinned_commit_id: sr.pinned_commit_id.clone(),
            current_head_commit_id: resolved_commit_id.clone(),
            current_head_label,
            last_synced_commit_id,
            part_occurrence_id: sr.part_occurrence_id.clone(),
            overlay_paths: sr.overlay_paths.clone(),
            strip_base_materials: sr.strip_base_materials.clone(),
            allow_texture_rewrite: sr.allow_texture_rewrite,
            enabled: sr.enabled,
            notes: sr.notes.clone(),
            outdated,
            missing,
        };

        resolved_slots.push(ResolvedSlot {
            record: sr.clone(),
            summary,
            resolved_commit_id,
            resolved_asset_id: target_asset_id,
            files,
        });
    }

    let base_has_blend = new_base_files.iter().any(|f| f.role == FileRole::Blend);
    let base_has_pmx = new_base_files.iter().any(|f| f.role == FileRole::Pmx);
    let blender_ok = blender_available_on_host(settings);

    if comp.branch_role == BranchRole::ExportShadow {
        warnings.push(
            "PMX 导出影子分支禁止自动覆盖同步：请在 Blender 重导 PMX 后提交新快照，或点击「登记重导并对齐源版本」。"
                .to_string(),
        );
        let drift_status = if base_head_id.is_none() {
            BranchDriftStatus::UpstreamMissing
        } else if base_head_id != old_base_commit_id {
            BranchDriftStatus::BaseUpdated
        } else {
            BranchDriftStatus::UpToDate
        };
        let effective_compose_mode = override_compose_mode.unwrap_or(comp.compose_mode);
        return Ok(SyncContext {
            comp,
            branch_head_id,
            base_head_id,
            base_head_label,
            old_base_commit_id,
            old_base_label,
            resolved_slots,
            new_base_map,
            local_overlay_paths: BTreeMap::new(),
            conflicts: Vec::new(),
            file_changes: Vec::new(),
            unchanged_count: 0,
            effective_compose_mode,
            effective_recipe: effective_recipe.clone(),
            exact_restore_eligible: false,
            can_sync: false,
            requires_desktop_rebuild: false,
            blend_needs_desktop_warning: false,
            drift_status,
            warnings,
            pmx_compatibility: None,
        });
    }

    // Determine effective compose mode + PMX compatibility check
    let requested_mode = if let Some(m) = override_compose_mode {
        m
    } else if effective_recipe
        .as_ref()
        .is_some_and(|r| r.mode == vault_core::AssemblyRecipeMode::FileOverlay)
    {
        BranchComposeMode::FileOverlay
    } else {
        comp.compose_mode
    };
    let mut pmx_compatibility: Option<Value> = None;
    let mut requires_desktop_rebuild = false;
    let mut blend_needs_desktop_warning = false;
    let mut can_sync = base_head_id.is_some() && !any_slot_missing;

    let effective_compose_mode = match requested_mode {
        BranchComposeMode::BlendAssemble => {
            if !blender_ok {
                requires_desktop_rebuild = true;
                can_sync = false;
                warnings.push(
                    "BLEND_NEEDS_DESKTOP_REBUILD: 当前运行环境无 Blender，.blend 合装需在 Windows 桌面端执行。"
                        .to_string(),
                );
            }
            BranchComposeMode::BlendAssemble
        }
        BranchComposeMode::FileOverlay => BranchComposeMode::FileOverlay,
        BranchComposeMode::PmxAssemble => {
            if let Some(ref b_cid) = base_head_id {
                if base_has_pmx && !slot_pmx_inputs.is_empty() {
                    let mut resolve_slots = Vec::with_capacity(1 + slot_pmx_inputs.len());
                    resolve_slots.push(AssemblySlotInput {
                        slot: "body".to_string(),
                        asset_id: comp.base_asset_id.clone(),
                        commit_id: b_cid.clone(),
                        asset_name: None,
                        version_label: base_head_label.clone(),
                        character_name: None,
                        level: None,
                        occurrence_id: None,
                        part_asset_id: None,
                        parameters: None,
                    });
                    resolve_slots.extend(slot_pmx_inputs.clone());
                    if let Ok(resolved) = resolve_assembly_v2(
                        engine,
                        settings,
                        ResolveAssemblyRequest {
                            name: format!("{}:{}", comp.asset_id, comp.branch_name),
                            slots: resolve_slots,
                            requested_outputs: vec!["pmx".to_string()],
                            recipe: effective_recipe.clone(),
                        },
                    ) {
                        if !resolved.allowed_outputs.iter().any(|o| o == "pmx") {
                            warnings.push(
                                "PMX 兼容性检查未通过，无法执行 pmx_assemble。".to_string(),
                            );
                        }
                        pmx_compatibility = serde_json::to_value(&resolved).ok();
                    }
                } else {
                    warnings.push(
                        "基础素体或启用部件槽位中缺少 PMX 文件，将按可用文件回退或失败。"
                            .to_string(),
                    );
                }
            }
            BranchComposeMode::PmxAssemble
        }
        BranchComposeMode::Auto => {
            if let Some(ref b_cid) = base_head_id {
                if base_has_pmx && !slot_pmx_inputs.is_empty() {
                    let mut resolve_slots = Vec::with_capacity(1 + slot_pmx_inputs.len());
                    resolve_slots.push(AssemblySlotInput {
                        slot: "body".to_string(),
                        asset_id: comp.base_asset_id.clone(),
                        commit_id: b_cid.clone(),
                        asset_name: None,
                        version_label: base_head_label.clone(),
                        character_name: None,
                        level: None,
                        occurrence_id: None,
                        part_asset_id: None,
                        parameters: None,
                    });
                    resolve_slots.extend(slot_pmx_inputs.clone());
                    match resolve_assembly_v2(
                        engine,
                        settings,
                        ResolveAssemblyRequest {
                            name: format!("{}:{}", comp.asset_id, comp.branch_name),
                            slots: resolve_slots,
                            requested_outputs: vec!["pmx".to_string()],
                            recipe: effective_recipe.clone(),
                        },
                    ) {
                        Ok(resolved) => {
                            let pmx_ok = resolved.allowed_outputs.iter().any(|o| o == "pmx");
                            pmx_compatibility = serde_json::to_value(&resolved).ok();
                            if pmx_ok {
                                BranchComposeMode::PmxAssemble
                            } else {
                                warnings.push(
                                    "自动模式检测到 PMX 不可直接拼装，已回退至零拷贝 file_overlay。"
                                        .to_string(),
                                );
                                BranchComposeMode::FileOverlay
                            }
                        }
                        Err(e) => {
                            warnings.push(format!(
                                "自动模式 PMX 检查跳过 ({})，使用 file_overlay。",
                                e.message
                            ));
                            BranchComposeMode::FileOverlay
                        }
                    }
                } else {
                    BranchComposeMode::FileOverlay
                }
            } else {
                BranchComposeMode::FileOverlay
            }
        }
    };

    if effective_compose_mode != BranchComposeMode::BlendAssemble
        && base_has_blend
        && slot_has_blend
        && !blender_ok
    {
        blend_needs_desktop_warning = true;
        warnings.push(
            "BLEND_NEEDS_DESKTOP_REBUILD: 基础素体与部件槽位均包含 .blend 文件；当前无头环境将先完成 PMX/文件同步，.blend 请在 Windows 桌面端重建。"
                .to_string(),
        );
    }

    // 3-way local overlay detection & conflict detection
    let old_base_ci = build_ci_lookup(&old_base_map);
    let new_base_ci = build_ci_lookup(&new_base_map);
    let is_fresh_from_base =
        old_base_commit_id.is_none() && branch_head_id.is_some() && branch_head_id == base_head_id;

    let mut local_overlay_paths: BTreeMap<String, VersionFile> = BTreeMap::new();
    let mut conflicts: Vec<BranchSyncConflictItem> = Vec::new();
    let mut conflict_paths_ci: HashSet<String> = HashSet::new();

    if comp.preserve_local_overlays && !is_fresh_from_base && branch_head_id.is_some() {
        for (rel, bvf) in &branch_map {
            let key_ci = norm_rel_ci(rel);
            let is_explicit = explicit_overlay_paths_ci.contains(&key_ci);

            // Skip files synthesized identically by the last sync (e.g. merged PMX or rewritten textures)
            if !is_explicit
                && prev_generated_paths.contains(&key_ci)
                && last_synced_branch_ci.get(&key_ci) == Some(&bvf.blake3_hash)
            {
                continue;
            }
            // Skip files placed identically by a previously synced part slot
            if !is_explicit
                && prev_slot_file_hashes
                    .get(&key_ci)
                    .map(|set| set.contains(&bvf.blake3_hash))
                    .unwrap_or(false)
            {
                continue;
            }

            let old_base_vf = old_base_ci.get(&key_ci).copied();
            let new_base_vf = new_base_ci.get(&key_ci).copied();

            let is_local_change = if is_explicit {
                true
            } else if old_base_commit_id.is_some() {
                match old_base_vf {
                    Some(ob) => ob.blake3_hash != bvf.blake3_hash,
                    None => true,
                }
            } else {
                // No prior sync baseline and branch != base: files differing from base are local overlays
                match new_base_vf {
                    Some(nb) => nb.blake3_hash != bvf.blake3_hash,
                    None => true,
                }
            };

            if !is_local_change {
                continue;
            }

            // Conflict check: modified in both base and branch overlay with differing hashes
            let base_changed = match (old_base_vf, new_base_vf) {
                (Some(ob), Some(nb)) => ob.blake3_hash != nb.blake3_hash,
                (None, Some(_)) => true,
                (Some(_), None) => true, // deleted in base while edited on branch
                (None, None) => false,
            };

            if base_changed {
                let nb_hash = new_base_vf.map(|f| f.blake3_hash.as_str());
                if nb_hash != Some(bvf.blake3_hash.as_str()) {
                    let kind = if new_base_vf.is_none() {
                        "modify_delete"
                    } else if old_base_vf.is_none() {
                        "add_add"
                    } else {
                        "modify_modify"
                    };
                    conflict_paths_ci.insert(key_ci);
                    conflicts.push(BranchSyncConflictItem {
                        rel_path: rel.clone(),
                        role: bvf.role,
                        kind: kind.to_string(),
                        reason: match kind {
                            "modify_delete" => "基础分支已删除该文件，但派生分支进行了修改".to_string(),
                            "add_add" => "基础分支与派生分支均新增了同名文件且内容不同".to_string(),
                            _ => "基础分支与派生分支均修改了该文件且内容不同".to_string(),
                        },
                        base_old_hash: old_base_vf.map(|f| f.blake3_hash.clone()),
                        base_new_hash: new_base_vf.map(|f| f.blake3_hash.clone()),
                        branch_hash: Some(bvf.blake3_hash.clone()),
                        base_new_size: new_base_vf.map(|f| f.raw_size),
                        branch_size: Some(bvf.raw_size),
                    });
                }
            }

            local_overlay_paths.insert(rel.clone(), bvf.clone());
        }
    }

    // Build file_changes preview (for file_overlay & overview across modes)
    let mut file_changes: Vec<BranchSyncFileChange> = Vec::new();
    let mut unchanged_count: u64 = 0;
    let branch_ci = build_ci_lookup(&branch_map);

    let mut planned: BTreeMap<String, (FileRole, String, String, u64)> = BTreeMap::new(); // rel -> (role, source, hash, size)
    for vf in new_base_map.values() {
        planned.insert(
            vf.rel_path.clone(),
            (vf.role, "base".to_string(), vf.blake3_hash.clone(), vf.raw_size),
        );
    }
    for rs in &resolved_slots {
        if !rs.record.enabled || rs.record.source_kind == BranchSlotSourceKind::BranchOverlay {
            continue;
        }
        for vf in &rs.files {
            if is_slot_internal_manifest(&vf.rel_path) {
                continue;
            }
            planned.insert(
                vf.rel_path.clone(),
                (
                    vf.role,
                    format!("slot:{}", rs.record.slot),
                    vf.blake3_hash.clone(),
                    vf.raw_size,
                ),
            );
        }
    }
    for (rel, vf) in &local_overlay_paths {
        if !conflict_paths_ci.contains(&norm_rel_ci(rel)) {
            planned.insert(
                rel.clone(),
                (vf.role, "overlay".to_string(), vf.blake3_hash.clone(), vf.raw_size),
            );
        }
    }

    let planned_ci: HashSet<String> = planned.keys().map(|k| norm_rel_ci(k)).collect();
    for (rel, (role, source, hash, size)) in &planned {
        let key_ci = norm_rel_ci(rel);
        if conflict_paths_ci.contains(&key_ci) {
            file_changes.push(BranchSyncFileChange {
                rel_path: rel.clone(),
                role: *role,
                action: "conflict".to_string(),
                source: source.clone(),
                blake3_hash: Some(hash.clone()),
                raw_size: Some(*size),
            });
            continue;
        }
        match branch_ci.get(&key_ci).copied() {
            None => file_changes.push(BranchSyncFileChange {
                rel_path: rel.clone(),
                role: *role,
                action: "add".to_string(),
                source: source.clone(),
                blake3_hash: Some(hash.clone()),
                raw_size: Some(*size),
            }),
            Some(cur) if cur.blake3_hash != *hash => file_changes.push(BranchSyncFileChange {
                rel_path: rel.clone(),
                role: *role,
                action: "update".to_string(),
                source: source.clone(),
                blake3_hash: Some(hash.clone()),
                raw_size: Some(*size),
            }),
            Some(_) => unchanged_count += 1,
        }
    }
    for vf in branch_map.values() {
        let key_ci = norm_rel_ci(&vf.rel_path);
        if !planned_ci.contains(&key_ci) && !conflict_paths_ci.contains(&key_ci) {
            file_changes.push(BranchSyncFileChange {
                rel_path: vf.rel_path.clone(),
                role: vf.role,
                action: "remove".to_string(),
                source: "base".to_string(),
                blake3_hash: None,
                raw_size: None,
            });
        }
    }

    let base_outdated = base_head_id.is_some() && base_head_id != old_base_commit_id;
    let drift_status = if base_head_id.is_none() || any_slot_missing {
        BranchDriftStatus::UpstreamMissing
    } else if !conflicts.is_empty() {
        BranchDriftStatus::Conflict
    } else if requires_desktop_rebuild {
        BranchDriftStatus::NeedsDesktopRebuild
    } else if base_outdated && any_slot_outdated {
        BranchDriftStatus::BothUpdated
    } else if base_outdated {
        BranchDriftStatus::BaseUpdated
    } else if any_slot_outdated {
        BranchDriftStatus::PartUpdated
    } else {
        BranchDriftStatus::UpToDate
    };

    // Determine exact PMX restore eligibility for preview cards
    let exact_restore_eligible = if base_has_pmx {
        let base_files_vec: Vec<VersionFile> = new_base_map.values().cloned().collect();
        if let Some(base_pmx_vf) = select_primary_pmx(&base_files_vec) {
            let base_mf = load_pmx_exact_restore_manifest(engine, &base_files_vec);
            let mut slot_mfs: Vec<(Option<scanner_pmx::pmx_codec::PmxExactRestoreManifest>, String)> =
                Vec::new();
            let mut strip_active = false;
            for rs in &resolved_slots {
                if !rs.record.enabled || rs.record.source_kind == BranchSlotSourceKind::BranchOverlay {
                    continue;
                }
                let ov = extract_slot_override_from_params_and_recipe(
                    &rs.record.slot,
                    None,
                    effective_recipe.as_ref(),
                );
                if !rs.record.strip_base_materials.is_empty() || !ov.strip_base_materials.is_empty() {
                    strip_active = true;
                }
                if let Some(spmx) = select_primary_pmx(&rs.files) {
                    let smf = load_pmx_exact_restore_manifest(engine, &rs.files);
                    slot_mfs.push((smf, spmx.blake3_hash.clone()));
                }
            }
            if slot_mfs.is_empty() {
                false
            } else {
                let mut refs: Vec<(Option<&scanner_pmx::pmx_codec::PmxExactRestoreManifest>, &str)> =
                    Vec::with_capacity(1 + slot_mfs.len());
                refs.push((base_mf.as_ref(), base_pmx_vf.blake3_hash.as_str()));
                for (mf, h) in &slot_mfs {
                    refs.push((mf.as_ref(), h.as_str()));
                }
                check_exact_restore_eligible(&refs, strip_active)
            }
        } else {
            false
        }
    } else {
        false
    };

    Ok(SyncContext {
        comp,
        branch_head_id,
        base_head_id,
        base_head_label,
        old_base_commit_id,
        old_base_label,
        resolved_slots,
        new_base_map,
        local_overlay_paths,
        conflicts,
        file_changes,
        unchanged_count,
        effective_compose_mode,
        effective_recipe,
        exact_restore_eligible,
        can_sync,
        requires_desktop_rebuild,
        blend_needs_desktop_warning,
        drift_status,
        warnings,
        pmx_compatibility,
    })
}

// -----------------------------------------------------------------------------
// Public API Functions
// -----------------------------------------------------------------------------

pub fn list_branch_compositions_v2(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
) -> Result<BranchCompositionsListResponse, ApiError> {
    let compositions = engine.list_branch_compositions_for_asset(asset_id_or_variant)?;
    let dependents = engine.list_dependent_branch_compositions(asset_id_or_variant, None)?;
    Ok(BranchCompositionsListResponse {
        compositions,
        dependents,
    })
}

pub fn upsert_branch_composition_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    runtime_mode: &str,
    asset_id_or_variant: &str,
    input: UpsertBranchCompositionInput,
) -> Result<UpsertBranchCompositionResponse, ApiError> {
    let (asset_id, opt_variant_id) = engine.db().resolve_asset_ids(asset_id_or_variant)?;
    let branch_name = vault_core::v2_engine::validate_ref_name(&input.branch_name)?;
    validate_recipe_hooks_only(input.recipe.as_ref())?;

    let base_asset_id = match input
        .base_asset_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => engine.db().resolve_asset_ids(raw)?.0,
        None => asset_id.clone(),
    };
    let allow_main_shadow =
        input.branch_role == BranchRole::ExportShadow && base_asset_id != asset_id;
    if branch_name == vault_core::DEFAULT_BRANCH && !allow_main_shadow {
        return Err(ApiError::bad_request(
            "Default branch 'main' cannot be bound as a derived branch composition (allowed only for cross-asset export_shadow)",
        ));
    }
    let base_branch_name = {
        let b = input.base_branch_name.trim();
        if b.is_empty() {
            vault_core::DEFAULT_BRANCH.to_string()
        } else {
            vault_core::v2_engine::validate_ref_name(b)?
        }
    };

    // Cycle check upfront before creating refs or extracting L1 parts
    engine.db().check_branch_composition_cycle(
        &asset_id,
        &branch_name,
        &base_asset_id,
        &base_branch_name,
    )?;

    let mut warnings = Vec::new();

    // Optional: create branch ref from base head (or explicit fromCommitId)
    if input.create_branch_from_base {
        let exists = engine
            .db()
            .get_ref(&asset_id, RefKind::Branch, &branch_name)?
            .is_some();
        if !exists {
            let base_head = engine
                .db()
                .get_ref(&base_asset_id, RefKind::Branch, &base_branch_name)?
                .map(|r| r.target_version_id);

            let explicit_from = input
                .from_commit_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);

            let same_asset_target = if let Some(ref cid) = explicit_from {
                let ver = engine.db().get_version(cid)?;
                if opt_variant_id.as_deref() == Some(ver.variant_id.as_str()) {
                    Some(cid.clone())
                } else {
                    None
                }
            } else if base_asset_id == asset_id {
                base_head.clone()
            } else {
                None
            };

            if let Some(target_cid) = same_asset_target {
                engine.create_ref(&asset_id, RefKind::Branch, &branch_name, &target_cid, false)?;
            } else if input.branch_role == BranchRole::ExportShadow {
                // Never clone upstream `.blend` files onto a cross-asset PMX export shadow asset.
                // If this shadow asset already has its own `main` HEAD, branch a lightweight ref from it;
                // otherwise leave ref creation to the first PMX snapshot commit.
                if let Some(own_head) = engine
                    .db()
                    .get_ref(&asset_id, RefKind::Branch, vault_core::DEFAULT_BRANCH)?
                    .map(|r| r.target_version_id)
                {
                    engine.create_ref(&asset_id, RefKind::Branch, &branch_name, &own_head, false)?;
                }
            } else if let Some(ref cross_base_cid) = explicit_from.or(base_head) {
                // Cross-asset branch creation: clone base files zero-copy as initial branch commit.
                let base_files = engine.db().list_version_files(cross_base_cid)?;
                let entries: Vec<SynthesizedCommitEntry> = base_files
                    .into_iter()
                    .map(|vf| SynthesizedCommitEntry {
                        rel_path: vf.rel_path,
                        role: vf.role,
                        source: CommitEntrySource::ExistingHash {
                            blake3_hash: vf.blake3_hash,
                            raw_size: vf.raw_size,
                        },
                    })
                    .collect();
                engine.create_commit_from_entries(
                    &asset_id,
                    &branch_name,
                    &[],
                    None,
                    &format!("从跨资产基础分支 {base_branch_name} 创建派生分支"),
                    false,
                    Some(&format!("branch_init:{base_branch_name}")),
                    entries,
                )?;
            } else {
                return Err(ApiError::bad_request(format!(
                    "无法创建分支 '{branch_name}'：基础分支 '{base_branch_name}' 尚无任何提交"
                )));
            }
        }
    }

    // Optional: auto-extract L1 part occurrences to L2 standalone part assets
    let mut final_slots: Vec<BranchCompositionSlotInput> = Vec::with_capacity(input.slots.len());
    for (idx, mut slot) in input.slots.into_iter().enumerate() {
        slot.ordinal = if slot.ordinal == 0 {
            idx as i64
        } else {
            slot.ordinal
        };

        if input.auto_extract_l1
            && slot.source_kind == BranchSlotSourceKind::PartOccurrence
            && slot.enabled
        {
            if let Some(ref occ_id) = slot
                .part_occurrence_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
            {
                let item = engine.db().get_part_wardrobe_item(occ_id)?;
                let part_asset_id = if let Some(existing_aid) = item.part_asset_id.filter(|aid| {
                    engine.db().get_asset_record(aid).is_ok()
                }) {
                    existing_aid
                } else {
                    let ext = extract_part_v2(
                        engine,
                        settings,
                        occ_id,
                        ExtractPartRequest::default(),
                    )?;
                    warnings.extend(ext.warnings);
                    ext.part_asset_id
                };
                slot.source_kind = BranchSlotSourceKind::PartAsset;
                slot.target_asset_id = Some(part_asset_id);
                if slot
                    .target_branch_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_none()
                {
                    slot.target_branch_name = Some(vault_core::DEFAULT_BRANCH.to_string());
                }
            }
        }

        final_slots.push(slot);
    }

    let is_export_shadow = input.branch_role == BranchRole::ExportShadow;
    let effective_auto_sync = if is_export_shadow {
        false
    } else {
        input.auto_sync
    };

    let (comp, _) = engine.db().upsert_branch_composition_with_recipe(
        &asset_id,
        &branch_name,
        &base_asset_id,
        &base_branch_name,
        input.branch_role,
        input.compose_mode,
        effective_auto_sync,
        input.preserve_local_overlays,
        input.recipe.as_ref(),
        &final_slots,
    )?;

    if is_export_shadow {
        let shadow_source_commit_id = input
            .source_commit_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                if input.create_branch_from_base {
                    input
                        .from_commit_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .or_else(|| {
                            engine
                                .db()
                                .get_ref(&base_asset_id, RefKind::Branch, &base_branch_name)
                                .ok()
                                .flatten()
                                .map(|r| r.target_version_id)
                        })
                } else {
                    None
                }
            });

        if let Some(src_cid) = shadow_source_commit_id {
            let src_ver = validate_commit_belongs_to_asset(
                engine,
                &src_cid,
                &base_asset_id,
                "源工程提交",
            )?;
            let shadow_head = engine
                .db()
                .get_ref(&asset_id, RefKind::Branch, &branch_name)?
                .map(|r| r.target_version_id);

            if let Some(ref sh_cid) = shadow_head {
                if sh_cid != &src_ver.id {
                    let dep = DependencyRecord {
                        id: Uuid::new_v4().to_string(),
                        owner_commit_id: sh_cid.clone(),
                        target_asset_id: base_asset_id.clone(),
                        target_commit_id: src_ver.id.clone(),
                        role: "exported_from".to_string(),
                        required: false,
                        rel_path_override: None,
                        notes: format!("{base_branch_name}@{}", src_ver.version_label),
                    };
                    engine.upsert_commit_dependency_by_role(sh_cid, "exported_from", &dep)?;
                }
            }

            let init_msg = format!(
                "已关联源工程 {base_branch_name}@{}",
                src_ver.version_label
            );
            let report = json!({
                "mode": "export_shadow_init",
                "sourceCommitId": src_ver.id,
                "sourceVersionLabel": src_ver.version_label,
                "shadowCommitId": shadow_head,
                "initializedAt": Utc::now().to_rfc3339(),
            });
            engine.update_branch_composition_sync_state(
                &comp.id,
                Some(&src_ver.id),
                shadow_head.as_deref(),
                "synced",
                &init_msg,
                Some(&report),
            )?;
        }
    }

    let initial_sync = if !is_export_shadow && input.run_initial_sync {
        Some(
            execute_branch_sync_v2(
                engine,
                settings,
                runtime_mode,
                &comp.id,
                ExecuteBranchSyncRequest::default(),
            )?
            .inner,
        )
    } else {
        None
    };

    let summary = engine.get_branch_composition_summary(&comp.id)?;
    Ok(UpsertBranchCompositionResponse {
        composition: summary,
        initial_sync,
        warnings,
    })
}

pub fn delete_branch_composition_v2(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
    comp_id: &str,
) -> Result<DeleteBranchCompositionResponse, ApiError> {
    let (asset_id, _) = engine.db().resolve_asset_ids(asset_id_or_variant)?;
    let (comp, _) = engine
        .get_branch_composition(comp_id)?
        .ok_or_else(|| ApiError::not_found(format!("Branch composition not found: {comp_id}")))?;
    if comp.asset_id != asset_id {
        return Err(ApiError::not_found(format!(
            "Branch composition '{comp_id}' does not belong to asset '{asset_id}'"
        )));
    }
    let deleted = engine.delete_branch_composition(comp_id)?;
    Ok(DeleteBranchCompositionResponse {
        deleted,
        asset_id,
        composition_id: comp_id.to_string(),
    })
}

pub fn preview_branch_sync_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    comp_id: &str,
    req: PreviewBranchSyncRequest,
) -> Result<BranchSyncPreviewHttpResponse, ApiError> {
    validate_recipe_hooks_only(req.override_recipe.as_ref())?;
    let ctx = build_sync_context(
        engine,
        settings,
        comp_id,
        req.override_compose_mode,
        req.override_recipe.as_ref(),
    )?;
    validate_recipe_hooks_only(ctx.effective_recipe.as_ref())?;
    let inner = BranchSyncPreviewResponse {
        composition_id: ctx.comp.id,
        asset_id: ctx.comp.asset_id,
        branch_name: ctx.comp.branch_name,
        base_asset_id: ctx.comp.base_asset_id,
        base_branch_name: ctx.comp.base_branch_name,
        old_base_commit_id: ctx.old_base_commit_id,
        old_base_label: ctx.old_base_label,
        new_base_commit_id: ctx.base_head_id,
        new_base_label: ctx.base_head_label,
        effective_compose_mode: ctx.effective_compose_mode,
        can_sync: ctx.can_sync && ctx.conflicts.is_empty(),
        requires_desktop_rebuild: ctx.requires_desktop_rebuild,
        drift_status: ctx.drift_status,
        file_changes: ctx.file_changes,
        conflicts: ctx.conflicts,
        slot_updates: ctx.resolved_slots.into_iter().map(|s| s.summary).collect(),
        unchanged_count: ctx.unchanged_count,
        warnings: ctx.warnings,
        pmx_compatibility: ctx.pmx_compatibility,
    };
    Ok(BranchSyncPreviewHttpResponse {
        inner,
        effective_recipe: ctx.effective_recipe,
        exact_restore_eligible: ctx.exact_restore_eligible,
    })
}

pub fn execute_branch_sync_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    runtime_mode: &str,
    comp_id: &str,
    req: ExecuteBranchSyncRequest,
) -> Result<BranchSyncResultHttpResponse, ApiError> {
    let mut visited = HashSet::new();
    visited.insert(comp_id.to_string());
    execute_branch_sync_inner(engine, settings, runtime_mode, comp_id, req, &mut visited, 0)
}

fn execute_branch_sync_inner(
    engine: &VaultEngine,
    settings: &AppSettings,
    runtime_mode: &str,
    comp_id: &str,
    req: ExecuteBranchSyncRequest,
    visited: &mut HashSet<String>,
    depth: usize,
) -> Result<BranchSyncResultHttpResponse, ApiError> {
    validate_recipe_hooks_only(req.override_recipe.as_ref())?;
    let ctx = build_sync_context(
        engine,
        settings,
        comp_id,
        req.override_compose_mode,
        req.override_recipe.as_ref(),
    )?;
    validate_recipe_hooks_only(ctx.effective_recipe.as_ref())?;
    if ctx.comp.branch_role == BranchRole::ExportShadow {
        return Err(ApiError::bad_request_code(
            "EXPORT_SHADOW_MANUAL_ONLY",
            "PMX 导出影子分支禁止自动覆盖同步：请在 Blender 重导 PMX 后提交新快照，或使用 mark-synced 登记对齐。",
        ));
    }
    let mut warnings = ctx.warnings.clone();

    let Some(new_base_commit_id) = ctx.base_head_id.clone() else {
        let msg = format!(
            "上游基础分支 '{}:{}' 不存在或尚无提交",
            ctx.comp.base_asset_id, ctx.comp.base_branch_name
        );
        let _ = engine.update_branch_composition_sync_state(
            &ctx.comp.id,
            ctx.comp.last_synced_base_commit_id.as_deref(),
            ctx.comp.last_synced_branch_commit_id.as_deref(),
            "error",
            &msg,
            None,
        );
        return Ok(BranchSyncResultHttpResponse::plain(BranchSyncResult {
            composition_id: ctx.comp.id,
            asset_id: ctx.comp.asset_id,
            branch_name: ctx.comp.branch_name,
            status: "upstream_missing".to_string(),
            effective_compose_mode: ctx.effective_compose_mode,
            commit: None,
            branch_ref: None,
            requires_desktop_rebuild: false,
            conflict_count: 0,
            warnings,
            message: msg,
            cascaded_outcomes: Vec::new(),
        }));
    };

    if ctx.effective_compose_mode == BranchComposeMode::BlendAssemble && ctx.requires_desktop_rebuild
    {
        let msg = "当前环境无 Blender，.blend 派生分支需要在 Windows 桌面端重建。".to_string();
        let report = json!({
            "effectiveComposeMode": ctx.effective_compose_mode.as_str(),
            "requiresDesktopRebuild": true,
            "warnings": warnings,
            "checkedAt": Utc::now().to_rfc3339(),
        });
        let _ = engine.update_branch_composition_sync_state(
            &ctx.comp.id,
            ctx.comp.last_synced_base_commit_id.as_deref(),
            ctx.comp.last_synced_branch_commit_id.as_deref(),
            "needs_desktop_rebuild",
            &msg,
            Some(&report),
        );
        return Ok(BranchSyncResultHttpResponse::plain(BranchSyncResult {
            composition_id: ctx.comp.id,
            asset_id: ctx.comp.asset_id,
            branch_name: ctx.comp.branch_name,
            status: "needs_desktop_rebuild".to_string(),
            effective_compose_mode: ctx.effective_compose_mode,
            commit: None,
            branch_ref: None,
            requires_desktop_rebuild: true,
            conflict_count: 0,
            warnings,
            message: msg,
            cascaded_outcomes: Vec::new(),
        }));
    }

    // Check missing enabled slots
    let missing_slots: Vec<String> = ctx
        .resolved_slots
        .iter()
        .filter(|s| s.record.enabled && s.summary.missing)
        .map(|s| s.record.slot.clone())
        .collect();
    if !missing_slots.is_empty() {
        let msg = format!("以下部件槽位缺失或尚未提取为 L2 资产: {}", missing_slots.join(", "));
        let _ = engine.update_branch_composition_sync_state(
            &ctx.comp.id,
            ctx.comp.last_synced_base_commit_id.as_deref(),
            ctx.comp.last_synced_branch_commit_id.as_deref(),
            "error",
            &msg,
            Some(&json!({ "missingSlots": missing_slots, "warnings": warnings })),
        );
        return Ok(BranchSyncResultHttpResponse::plain(BranchSyncResult {
            composition_id: ctx.comp.id,
            asset_id: ctx.comp.asset_id,
            branch_name: ctx.comp.branch_name,
            status: "error".to_string(),
            effective_compose_mode: ctx.effective_compose_mode,
            commit: None,
            branch_ref: None,
            requires_desktop_rebuild: false,
            conflict_count: 0,
            warnings,
            message: msg,
            cascaded_outcomes: Vec::new(),
        }));
    }

    // Validate conflict resolutions (`"base"` or `"branch"`)
    let mut unresolved: Vec<String> = Vec::new();
    let mut resolved_choices: HashMap<String, String> = HashMap::new();
    for c in &ctx.conflicts {
        let choice = req
            .resolutions
            .get(&c.rel_path)
            .or_else(|| {
                let ci = norm_rel_ci(&c.rel_path);
                req.resolutions
                    .iter()
                    .find(|(k, _)| norm_rel_ci(k) == ci)
                    .map(|(_, v)| v)
            })
            .map(|s| s.trim().to_ascii_lowercase());
        match choice.as_deref() {
            Some("base") => {
                resolved_choices.insert(norm_rel_ci(&c.rel_path), "base".to_string());
            }
            Some("branch") => {
                resolved_choices.insert(norm_rel_ci(&c.rel_path), "branch".to_string());
            }
            _ => unresolved.push(c.rel_path.clone()),
        }
    }
    if !unresolved.is_empty() {
        let msg = format!(
            "检测到 {} 个文件冲突，需要选择保留基础分支 (base) 或派生分支 (branch): {}",
            unresolved.len(),
            unresolved.join(", ")
        );
        let report = json!({
            "effectiveComposeMode": ctx.effective_compose_mode.as_str(),
            "conflicts": ctx.conflicts,
            "unresolvedPaths": unresolved,
            "warnings": warnings,
            "checkedAt": Utc::now().to_rfc3339(),
        });
        let _ = engine.update_branch_composition_sync_state(
            &ctx.comp.id,
            ctx.comp.last_synced_base_commit_id.as_deref(),
            ctx.comp.last_synced_branch_commit_id.as_deref(),
            "conflict",
            &msg,
            Some(&report),
        );
        return Ok(BranchSyncResultHttpResponse::plain(BranchSyncResult {
            composition_id: ctx.comp.id,
            asset_id: ctx.comp.asset_id,
            branch_name: ctx.comp.branch_name,
            status: "conflict".to_string(),
            effective_compose_mode: ctx.effective_compose_mode,
            commit: None,
            branch_ref: None,
            requires_desktop_rebuild: false,
            conflict_count: unresolved.len() as u64,
            warnings,
            message: msg,
            cascaded_outcomes: Vec::new(),
        }));
    }

    let conflict_ci: HashSet<String> = ctx
        .conflicts
        .iter()
        .map(|c| norm_rel_ci(&c.rel_path))
        .collect();

    // Synthesize entries according to `effective_compose_mode`
    let mut entry_map: BTreeMap<String, SynthesizedCommitEntry> = BTreeMap::new();
    let mut generated_paths: Vec<String> = Vec::new();
    let mut pmx_stats_to_store: Option<PmxQuickStats> = None;
    let mut exact_restore_attempted = false;
    let mut exact_restore_verified = false;
    let mut source_blake3: Option<String> = None;
    let mut output_blake3: Option<String> = None;
    let mut fallback_to_free_compose = false;
    let mut fallback_reason: Option<String> = None;
    let mut preserved_extra_assets: Vec<String> = Vec::new();
    let mut preserved_doc_files: Vec<String> = Vec::new();
    let mut prune_summary_json: Option<Value> = None;
    let mut consistency_report: Option<AssemblyConsistencyReport> = None;

    let enabled_part_slots: Vec<&ResolvedSlot> = ctx
        .resolved_slots
        .iter()
        .filter(|s| s.record.enabled && s.record.source_kind != BranchSlotSourceKind::BranchOverlay)
        .collect();

    match ctx.effective_compose_mode {
        BranchComposeMode::FileOverlay | BranchComposeMode::Auto => {
            for vf in ctx.new_base_map.values() {
                upsert_entry_ci(
                    &mut entry_map,
                    SynthesizedCommitEntry {
                        rel_path: vf.rel_path.clone(),
                        role: vf.role,
                        source: CommitEntrySource::ExistingHash {
                            blake3_hash: vf.blake3_hash.clone(),
                            raw_size: vf.raw_size,
                        },
                    },
                );
            }
            for rs in &enabled_part_slots {
                for vf in &rs.files {
                    if is_slot_internal_manifest(&vf.rel_path) {
                        continue;
                    }
                    upsert_entry_ci(
                        &mut entry_map,
                        SynthesizedCommitEntry {
                            rel_path: vf.rel_path.clone(),
                            role: vf.role,
                            source: CommitEntrySource::ExistingHash {
                                blake3_hash: vf.blake3_hash.clone(),
                                raw_size: vf.raw_size,
                            },
                        },
                    );
                }
            }
            apply_local_overlays(
                &mut entry_map,
                &ctx.local_overlay_paths,
                &conflict_ci,
                &resolved_choices,
            );
            // Carry forward base PMX quick stats when available
            if let Ok(base_ver) = engine.db().get_version(&new_base_commit_id) {
                pmx_stats_to_store = base_ver.pmx_stats;
            }
        }
        BranchComposeMode::PmxAssemble => {
            let base_files: Vec<VersionFile> = ctx.new_base_map.values().cloned().collect();
            let base_pmx_vf = select_primary_pmx(&base_files).ok_or_else(|| {
                ApiError::bad_request("基础素体提交中未找到 PMX 文件，无法执行 pmx_assemble")
            })?;
            let base_pmx_bytes = engine.read_blob(&base_pmx_vf.blake3_hash)?;
            let base_doc = parse_full_pmx_bytes(&base_pmx_bytes)
                .map_err(|e| ApiError::bad_request(format!("基础素体 PMX 解析失败: {e}")))?;
            let (base_tex_hashes, base_tex_files_ci) =
                collect_slot_textures(&base_files, &base_pmx_vf.rel_path);
            let base_all_files_ci = collect_all_files_ci(&base_files, &base_pmx_vf.rel_path);
            let base_manifest = load_pmx_exact_restore_manifest(engine, &base_files);

            let mut addons_loaded: Vec<LoadedPmxSlotForCompose> = Vec::new();
            let mut allow_tex_rewrite = req.allow_texture_rewrite.unwrap_or(true);
            for (idx, rs) in enabled_part_slots.iter().enumerate() {
                if let Some(slot_pmx_vf) = select_primary_pmx(&rs.files) {
                    let slot_ov = extract_slot_override_from_params_and_recipe(
                        &rs.record.slot,
                        None,
                        ctx.effective_recipe.as_ref(),
                    );
                    if req.allow_texture_rewrite.is_none() {
                        if let Some(flag) = slot_ov.allow_texture_rewrite {
                            if !flag {
                                allow_tex_rewrite = false;
                            }
                        } else if !rs.record.allow_texture_rewrite {
                            allow_tex_rewrite = false;
                        }
                    }
                    let slot_bytes = engine.read_blob(&slot_pmx_vf.blake3_hash)?;
                    let slot_doc = parse_full_pmx_bytes(&slot_bytes).map_err(|e| {
                        ApiError::bad_request(format!(
                            "槽位 '{}' PMX 解析失败: {e}",
                            rs.record.slot
                        ))
                    })?;
                    let (t_hashes, t_files_ci) =
                        collect_slot_textures(&rs.files, &slot_pmx_vf.rel_path);
                    let all_ci = collect_all_files_ci(&rs.files, &slot_pmx_vf.rel_path);
                    let slot_manifest = load_pmx_exact_restore_manifest(engine, &rs.files);
                    let mut strip_specs = rs.record.strip_base_materials.clone();
                    for s in slot_ov.strip_base_materials {
                        if !strip_specs.contains(&s) {
                            strip_specs.push(s);
                        }
                    }
                    let strip_indices =
                        resolve_strip_base_materials(&base_doc, &strip_specs);
                    addons_loaded.push(LoadedPmxSlotForCompose {
                        label: format!("{}_{}", sanitize_zip_segment(&rs.record.slot), idx + 1),
                        slot_key: Some(rs.record.slot.clone()),
                        doc: slot_doc,
                        pmx_blake3: Some(slot_pmx_vf.blake3_hash.clone()),
                        tex_hashes: t_hashes,
                        tex_files_ci: t_files_ci,
                        all_files_ci: all_ci,
                        strip_base_materials: strip_indices,
                        exact_restore_manifest: slot_manifest,
                    });
                }
            }

            if addons_loaded.is_empty() {
                let msg = "启用部件槽位中未找到可合装的 PMX 文件".to_string();
                return Err(ApiError::bad_request(msg));
            }

            let assembly_name = format!("{}_{}", ctx.comp.branch_name, ctx.comp.base_branch_name);
            let base_slot_key = ctx
                .effective_recipe
                .as_ref()
                .map(|r| r.base_slot.clone())
                .filter(|s| !s.trim().is_empty())
                .or_else(|| Some("body".to_string()));
            let assembled = assemble_pmx_from_slot_docs_with_recipe(
                &base_doc,
                &base_tex_hashes,
                &base_tex_files_ci,
                &base_all_files_ci,
                base_manifest.as_ref(),
                Some(&base_pmx_vf.blake3_hash),
                base_slot_key,
                addons_loaded,
                &assembly_name,
                allow_tex_rewrite,
                ctx.effective_recipe.as_ref(),
            )?;

            exact_restore_attempted = assembled.verification.exact_restore_attempted;
            exact_restore_verified = assembled.verification.exact_restore_verified;
            source_blake3 = assembled.verification.source_blake3.clone();
            output_blake3 = assembled.verification.output_blake3.clone();
            fallback_to_free_compose = assembled.verification.fallback_to_free_compose;
            fallback_reason = assembled.verification.fallback_reason.clone();
            preserved_extra_assets = assembled.preserved_extra_assets.clone();

            warnings.extend(assembled.warnings.clone());
            if !assembled.missing_textures.is_empty() {
                warnings.push(format!(
                    "合装后缺少引用贴图: {}",
                    assembled.missing_textures.join(", ")
                ));
            }

            if !assembled.errors.is_empty() {
                let err_msg = format!(
                    "PMX 装配或独立重读校验失败: {}",
                    assembled.errors.join("; ")
                );
                let report = json!({
                    "effectiveComposeMode": "pmx_assemble",
                    "errors": assembled.errors,
                    "warnings": warnings,
                    "verification": assembled.verification,
                    "exactRestoreAttempted": exact_restore_attempted,
                    "exactRestoreVerified": exact_restore_verified,
                    "sourceBlake3": source_blake3,
                    "outputBlake3": output_blake3,
                    "fallbackToFreeCompose": fallback_to_free_compose,
                    "fallbackReason": fallback_reason,
                    "preservedExtraAssets": preserved_extra_assets,
                    "checkedAt": Utc::now().to_rfc3339(),
                });
                let _ = engine.update_branch_composition_sync_state(
                    &ctx.comp.id,
                    ctx.comp.last_synced_base_commit_id.as_deref(),
                    ctx.comp.last_synced_branch_commit_id.as_deref(),
                    "error",
                    &err_msg,
                    Some(&report),
                );
                return Ok(BranchSyncResultHttpResponse {
                    inner: BranchSyncResult {
                        composition_id: ctx.comp.id,
                        asset_id: ctx.comp.asset_id,
                        branch_name: ctx.comp.branch_name,
                        status: "error".to_string(),
                        effective_compose_mode: BranchComposeMode::PmxAssemble,
                        commit: None,
                        branch_ref: None,
                        requires_desktop_rebuild: false,
                        conflict_count: 0,
                        warnings,
                        message: err_msg,
                        cascaded_outcomes: Vec::new(),
                    },
                    exact_restore_attempted,
                    exact_restore_verified,
                    source_blake3,
                    output_blake3,
                    fallback_to_free_compose,
                    fallback_reason,
                    preserved_extra_assets,
                    preserved_doc_files,
                    consistency_report: None,
                });
            }

            // Resolve base PMX parent directory so assembled textures sit at exact paths relative to `base_pmx_vf.rel_path`
            let pmx_parent = std::path::Path::new(&base_pmx_vf.rel_path)
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .filter(|s| !s.is_empty() && s != ".")
                .unwrap_or_default();
            let include_doc_files = effective_include_doc_files(ctx.effective_recipe.as_ref());

            // Copy non-PMX files from new base zero-copy (skip author docs when explicitly disabled)
            for vf in ctx.new_base_map.values() {
                if vf.role != FileRole::Pmx {
                    if !include_doc_files
                        && !matches!(vf.role, FileRole::Blend | FileRole::Texture)
                        && is_author_doc_rel_path(&vf.rel_path)
                    {
                        continue;
                    }
                    upsert_entry_ci(
                        &mut entry_map,
                        SynthesizedCommitEntry {
                            rel_path: vf.rel_path.clone(),
                            role: vf.role,
                            source: CommitEntrySource::ExistingHash {
                                blake3_hash: vf.blake3_hash.clone(),
                                raw_size: vf.raw_size,
                            },
                        },
                    );
                }
            }

            // Write merged/rewritten textures zero-copy under `pmx_parent` (preserving rewritten `parts/<label>/...` paths!)
            let new_base_ci = build_ci_lookup(&ctx.new_base_map);
            let rewritten_ci: HashSet<String> = assembled
                .rewritten_paths
                .iter()
                .map(|p| norm_rel_ci(&prefix_pmx_parent(&pmx_parent, p)))
                .collect();
            let mut generated_seen_ci: HashSet<String> =
                generated_paths.iter().map(|p| norm_rel_ci(p)).collect();
            let mut record_generated = |p: String| {
                let ci = norm_rel_ci(&p);
                if generated_seen_ci.insert(ci) {
                    generated_paths.push(p);
                }
            };

            for (rel, vf) in &assembled.final_textures {
                let target_rel = prefix_pmx_parent(&pmx_parent, rel);
                let target_ci = norm_rel_ci(&target_rel);
                upsert_entry_ci(
                    &mut entry_map,
                    SynthesizedCommitEntry {
                        rel_path: target_rel.clone(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::ExistingHash {
                            blake3_hash: vf.blake3_hash.clone(),
                            raw_size: vf.raw_size,
                        },
                    },
                );
                let matches_base_same_hash = new_base_ci
                    .get(&target_ci)
                    .map(|bvf| bvf.blake3_hash == vf.blake3_hash)
                    .unwrap_or(false);
                if rewritten_ci.contains(&target_ci) || !matches_base_same_hash {
                    record_generated(target_rel);
                }
            }
            for p in &assembled.rewritten_paths {
                record_generated(prefix_pmx_parent(&pmx_parent, p));
            }

            // Also include non-PMX / non-texture helper files from part slots
            // (author docs are handled below by the collision-aware bundler).
            for rs in &enabled_part_slots {
                for vf in &rs.files {
                    if vf.role == FileRole::Pmx
                        || vf.role == FileRole::Texture
                        || is_slot_internal_manifest(&vf.rel_path)
                        || is_author_doc_rel_path(&vf.rel_path)
                    {
                        continue;
                    }
                    if !has_entry_ci(&entry_map, &vf.rel_path) {
                        upsert_entry_ci(
                            &mut entry_map,
                            SynthesizedCommitEntry {
                                rel_path: vf.rel_path.clone(),
                                role: vf.role,
                                source: CommitEntrySource::ExistingHash {
                                    blake3_hash: vf.blake3_hash.clone(),
                                    raw_size: vf.raw_size,
                                },
                            },
                        );
                    }
                }
            }

            // Bundle author doc files zero-copy with deterministic collision handling
            if include_doc_files {
                let base_single_model =
                    base_files.iter().filter(|f| f.role == FileRole::Pmx).count() <= 1;
                let mut slot_doc_meta: Vec<(String, &[VersionFile], String, bool)> = Vec::new();
                for rs in &enabled_part_slots {
                    let s_parent = select_primary_pmx(&rs.files)
                        .and_then(|p| Path::new(&p.rel_path).parent())
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .filter(|s| !s.is_empty() && s != ".")
                        .unwrap_or_default();
                    let s_single = rs.files.iter().filter(|f| f.role == FileRole::Pmx).count() <= 1;
                    slot_doc_meta.push((
                        rs.record.slot.clone(),
                        rs.files.as_slice(),
                        s_parent,
                        s_single,
                    ));
                }
                let slot_refs: Vec<(&str, &[VersionFile], &str, bool)> = slot_doc_meta
                    .iter()
                    .map(|(k, fs, p, single)| (k.as_str(), *fs, p.as_str(), *single))
                    .collect();
                let mut reserved_ci: HashSet<String> = entry_map
                    .keys()
                    .filter(|k| !is_author_doc_rel_path(k))
                    .map(|k| norm_rel_ci(k))
                    .collect();
                reserved_ci.insert(norm_rel_ci(&base_pmx_vf.rel_path));
                let merged_docs = collect_merged_author_doc_files(
                    &base_files,
                    &pmx_parent,
                    base_single_model,
                    &slot_refs,
                    &reserved_ci,
                );
                for (doc_rel, doc_vf) in merged_docs {
                    let target_rel = prefix_pmx_parent(&pmx_parent, &doc_rel);
                    let existing_rel = entry_map
                        .iter()
                        .find(|(k, e)| {
                            (norm_rel_ci(k) == norm_rel_ci(&target_rel)
                                || norm_rel_ci(k) == norm_rel_ci(&doc_rel))
                                && matches!(
                                    &e.source,
                                    CommitEntrySource::ExistingHash { blake3_hash, .. }
                                        if blake3_hash == &doc_vf.blake3_hash
                                )
                        })
                        .map(|(k, _)| k.clone());
                    if let Some(actual_rel) = existing_rel {
                        preserved_doc_files.push(actual_rel);
                    } else {
                        upsert_entry_ci(
                            &mut entry_map,
                            SynthesizedCommitEntry {
                                rel_path: target_rel.clone(),
                                role: FileRole::Other,
                                source: CommitEntrySource::ExistingHash {
                                    blake3_hash: doc_vf.blake3_hash.clone(),
                                    raw_size: doc_vf.raw_size,
                                },
                            },
                        );
                        preserved_doc_files.push(target_rel);
                    }
                }
            }

            // Write assembled PMX at base primary PMX path
            record_generated(base_pmx_vf.rel_path.clone());
            upsert_entry_ci(
                &mut entry_map,
                SynthesizedCommitEntry {
                    rel_path: base_pmx_vf.rel_path.clone(),
                    role: FileRole::Pmx,
                    source: CommitEntrySource::RawBytes {
                        bytes: assembled.pmx_bytes,
                    },
                },
            );

            // Apply branch-local overlays (respecting conflict choices)
            apply_local_overlays(
                &mut entry_map,
                &ctx.local_overlay_paths,
                &conflict_ci,
                &resolved_choices,
            );

            pmx_stats_to_store = Some(extract_pmx_stats_from_quick(&assembled.stats));
        }
        BranchComposeMode::BlendAssemble => {
            let base_files: Vec<VersionFile> = ctx.new_base_map.values().cloned().collect();
            let base_blend_vf = select_primary_blend(&base_files).ok_or_else(|| {
                ApiError::bad_request("基础素体提交中未找到 .blend 文件，无法执行 blend_assemble")
            })?;
            let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
            let base_blend_path = tmp.path().join("base.blend");
            fs::write(&base_blend_path, engine.read_blob(&base_blend_vf.blake3_hash)?)
                .map_err(|e| ApiError::internal(e.to_string()))?;

            let mut part_blend_paths = Vec::new();
            let mut slot_overrides: Vec<SlotAssemblyOverride> = Vec::new();
            for (idx, rs) in enabled_part_slots.iter().enumerate() {
                slot_overrides.push(extract_slot_override_from_params_and_recipe(
                    &rs.record.slot,
                    None,
                    ctx.effective_recipe.as_ref(),
                ));
                if let Some(pvf) = select_primary_blend(&rs.files) {
                    let dst = tmp
                        .path()
                        .join(format!("{:02}_{}.blend", idx, sanitize_zip_segment(&rs.record.slot)));
                    fs::write(&dst, engine.read_blob(&pvf.blake3_hash)?)
                        .map_err(|e| ApiError::internal(e.to_string()))?;
                    part_blend_paths.push(dst);
                }
            }
            if part_blend_paths.is_empty() {
                return Err(ApiError::bad_request(
                    "启用部件槽位中未找到可合装的 .blend 文件",
                ));
            }
            let hooks_dir_opt = validate_and_resolve_hooks_dir(
                engine,
                runtime_mode,
                ctx.effective_recipe.as_ref(),
            )?;
            validate_recipe_reference_blend_path(
                engine,
                settings,
                ctx.effective_recipe.as_ref(),
            )?;
            let (eff_recipe, hide_base_objects, policy_str, preserve_physics) =
                build_effective_blender_recipe(ctx.effective_recipe.as_ref(), &slot_overrides);
            let (prune_unused_bones, prune_orphan_physics_helpers) = eff_recipe
                .blender
                .as_ref()
                .map(|b| (b.prune_unused_bones, b.prune_orphan_physics_helpers))
                .unwrap_or((false, None));
            let recipe_path = tmp.path().join("recipe.json");
            let recipe_bytes = serde_json::to_vec_pretty(&eff_recipe)
                .map_err(|e| ApiError::internal(format!("Serialize recipe.json failed: {e}")))?;
            fs::write(&recipe_path, recipe_bytes).map_err(|e| ApiError::internal(e.to_string()))?;

            let out_blend = tmp.path().join("assembled.blend");
            let py_res = run_python_assemble_blend(
                &settings.python_path,
                &base_blend_path,
                &part_blend_paths,
                &out_blend,
                &hide_base_objects,
                Some(settings.blender_path.trim()),
                Some(&recipe_path),
                hooks_dir_opt.as_deref(),
                Some(&policy_str),
                preserve_physics,
                prune_unused_bones,
                prune_orphan_physics_helpers,
            )
            .map_err(ApiError::bad_request)?;
            let prune_summary = parse_assemble_prune_summary(&py_res);
            prune_summary_json = serde_json::to_value(&prune_summary).ok();
            consistency_report = py_res
                .get("verification")
                .and_then(|v| parse_consistency_report(v, &out_blend));
            let ok = py_res.get("ok").and_then(Value::as_bool).unwrap_or(false)
                && py_res.get("verified").and_then(Value::as_bool).unwrap_or(false)
                && out_blend.is_file();
            if !ok {
                let err_msg = py_res
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Blender 装配或二次重开校验失败")
                    .to_string();
                let _ = engine.update_branch_composition_sync_state(
                    &ctx.comp.id,
                    ctx.comp.last_synced_base_commit_id.as_deref(),
                    ctx.comp.last_synced_branch_commit_id.as_deref(),
                    "error",
                    &err_msg,
                    Some(&py_res),
                );
                return Ok(BranchSyncResultHttpResponse {
                    inner: BranchSyncResult {
                        composition_id: ctx.comp.id,
                        asset_id: ctx.comp.asset_id,
                        branch_name: ctx.comp.branch_name,
                        status: "error".to_string(),
                        effective_compose_mode: BranchComposeMode::BlendAssemble,
                        commit: None,
                        branch_ref: None,
                        requires_desktop_rebuild: false,
                        conflict_count: 0,
                        warnings,
                        message: err_msg,
                        cascaded_outcomes: Vec::new(),
                    },
                    exact_restore_attempted: false,
                    exact_restore_verified: false,
                    source_blake3: None,
                    output_blake3: None,
                    fallback_to_free_compose: false,
                    fallback_reason: None,
                    preserved_extra_assets: Vec::new(),
                    preserved_doc_files: Vec::new(),
                    consistency_report,
                });
            }
            let assembled_bytes =
                fs::read(&out_blend).map_err(|e| ApiError::internal(e.to_string()))?;
            let include_doc_files = effective_include_doc_files(ctx.effective_recipe.as_ref());
            let blend_parent = Path::new(&base_blend_vf.rel_path)
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .filter(|s| !s.is_empty() && s != ".")
                .unwrap_or_default();

            for vf in ctx.new_base_map.values() {
                if vf.role != FileRole::Blend {
                    if !include_doc_files
                        && !matches!(vf.role, FileRole::Pmx | FileRole::Texture)
                        && is_author_doc_rel_path(&vf.rel_path)
                    {
                        continue;
                    }
                    entry_map.insert(
                        vf.rel_path.clone(),
                        SynthesizedCommitEntry {
                            rel_path: vf.rel_path.clone(),
                            role: vf.role,
                            source: CommitEntrySource::ExistingHash {
                                blake3_hash: vf.blake3_hash.clone(),
                                raw_size: vf.raw_size,
                            },
                        },
                    );
                }
            }
            if include_doc_files {
                let base_single_model =
                    base_files.iter().filter(|f| f.role == FileRole::Blend).count() <= 1;
                let mut slot_doc_meta: Vec<(String, &[VersionFile], String, bool)> = Vec::new();
                for rs in &enabled_part_slots {
                    let s_parent = select_primary_blend(&rs.files)
                        .and_then(|p| Path::new(&p.rel_path).parent())
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .filter(|s| !s.is_empty() && s != ".")
                        .unwrap_or_default();
                    let s_single = rs.files.iter().filter(|f| f.role == FileRole::Blend).count() <= 1;
                    slot_doc_meta.push((
                        rs.record.slot.clone(),
                        rs.files.as_slice(),
                        s_parent,
                        s_single,
                    ));
                }
                let slot_refs: Vec<(&str, &[VersionFile], &str, bool)> = slot_doc_meta
                    .iter()
                    .map(|(k, fs, p, single)| (k.as_str(), *fs, p.as_str(), *single))
                    .collect();
                let mut reserved_ci: HashSet<String> = entry_map
                    .keys()
                    .filter(|k| !is_author_doc_rel_path(k))
                    .map(|k| norm_rel_ci(k))
                    .collect();
                reserved_ci.insert(norm_rel_ci(&base_blend_vf.rel_path));
                let merged_docs = collect_merged_author_doc_files(
                    &base_files,
                    &blend_parent,
                    base_single_model,
                    &slot_refs,
                    &reserved_ci,
                );
                for (doc_rel, doc_vf) in merged_docs {
                    let target_rel = prefix_pmx_parent(&blend_parent, &doc_rel);
                    let existing_rel = entry_map
                        .iter()
                        .find(|(k, e)| {
                            (norm_rel_ci(k) == norm_rel_ci(&target_rel)
                                || norm_rel_ci(k) == norm_rel_ci(&doc_rel))
                                && matches!(
                                    &e.source,
                                    CommitEntrySource::ExistingHash { blake3_hash, .. }
                                        if blake3_hash == &doc_vf.blake3_hash
                                )
                        })
                        .map(|(k, _)| k.clone());
                    if let Some(actual_rel) = existing_rel {
                        preserved_doc_files.push(actual_rel);
                    } else {
                        upsert_entry_ci(
                            &mut entry_map,
                            SynthesizedCommitEntry {
                                rel_path: target_rel.clone(),
                                role: FileRole::Other,
                                source: CommitEntrySource::ExistingHash {
                                    blake3_hash: doc_vf.blake3_hash.clone(),
                                    raw_size: doc_vf.raw_size,
                                },
                            },
                        );
                        preserved_doc_files.push(target_rel);
                    }
                }
            }
            generated_paths.push(base_blend_vf.rel_path.clone());
            entry_map.insert(
                base_blend_vf.rel_path.clone(),
                SynthesizedCommitEntry {
                    rel_path: base_blend_vf.rel_path.clone(),
                    role: FileRole::Blend,
                    source: CommitEntrySource::RawBytes {
                        bytes: assembled_bytes,
                    },
                },
            );
            apply_local_overlays(
                &mut entry_map,
                &ctx.local_overlay_paths,
                &conflict_ci,
                &resolved_choices,
            );
        }
    }

    // Build DAG parents:
    // - Same-asset sync records 2 parents `[prev_branch_head, new_base_commit]` (dashed merge edge in BranchGraph!).
    // - Cross-asset sync keeps `[prev_branch_head]` in `commit_parents` and links base via `dependencies`.
    let mut parent_commit_ids: Vec<String> = Vec::new();
    if let Some(ref ph) = ctx.branch_head_id {
        parent_commit_ids.push(ph.clone());
    }
    if ctx.comp.base_asset_id == ctx.comp.asset_id
        && !parent_commit_ids.iter().any(|p| p == &new_base_commit_id)
    {
        parent_commit_ids.push(new_base_commit_id.clone());
    }

    let base_label = ctx
        .base_head_label
        .clone()
        .unwrap_or_else(|| new_base_commit_id.chars().take(8).collect());
    let source_ref = format!("branch_sync:{}@{}", ctx.comp.base_branch_name, base_label);
    let message = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            format!(
                "同步素体 {} ({}) · 模式 {} · {} 个部件层",
                ctx.comp.base_branch_name,
                base_label,
                ctx.effective_compose_mode.as_str(),
                enabled_part_slots.len()
            )
        });

    let entries: Vec<SynthesizedCommitEntry> = entry_map.into_values().collect();
    let commit_res = engine.create_commit_from_entries(
        &ctx.comp.asset_id,
        &ctx.comp.branch_name,
        &parent_commit_ids,
        req.version_label.as_deref(),
        &message,
        false,
        Some(&source_ref),
        entries,
    )?;

    let new_commit_id = commit_res.commit.id.clone();

    // Update commit pmx_stats if we have fresh PMX quick stats
    let final_commit = if let Some(ref stats) = pmx_stats_to_store {
        set_version_pmx_stats(engine, &new_commit_id, stats)?;
        build_commit_graph_node(engine.db(), engine.cas(), &ctx.comp.asset_id, &new_commit_id)
            .unwrap_or(commit_res.commit)
    } else {
        commit_res.commit
    };

    // Persist provenance `dependencies` (`base_body` + `part_slot`) & `assembly_slots`
    let mut deps: Vec<DependencyRecord> = vec![DependencyRecord {
        id: Uuid::new_v4().to_string(),
        owner_commit_id: new_commit_id.clone(),
        target_asset_id: ctx.comp.base_asset_id.clone(),
        target_commit_id: new_base_commit_id.clone(),
        role: "base_body".to_string(),
        required: true,
        rel_path_override: None,
        notes: format!("{}@{}", ctx.comp.base_branch_name, base_label),
    }];
    let mut slot_rows: Vec<AssemblySlotRecord> = Vec::new();
    for rs in &enabled_part_slots {
        if let (Some(ref taid), Some(ref tcid)) = (&rs.resolved_asset_id, &rs.resolved_commit_id) {
            slot_rows.push(AssemblySlotRecord {
                id: Uuid::new_v4().to_string(),
                owner_commit_id: new_commit_id.clone(),
                slot: rs.record.slot.clone(),
                ordinal: rs.record.ordinal,
                target_asset_id: taid.clone(),
                target_commit_id: tcid.clone(),
                parameters: json!({
                    "trackingMode": rs.record.tracking_mode.as_str(),
                    "stripBaseMaterials": rs.record.strip_base_materials,
                    "allowTextureRewrite": rs.record.allow_texture_rewrite,
                }),
            });
            deps.push(DependencyRecord {
                id: Uuid::new_v4().to_string(),
                owner_commit_id: new_commit_id.clone(),
                target_asset_id: taid.clone(),
                target_commit_id: tcid.clone(),
                role: "part_slot".to_string(),
                required: true,
                rel_path_override: None,
                notes: format!("slot:{}", rs.record.slot),
            });
        }
    }
    engine.db().replace_commit_dependencies(&new_commit_id, &deps)?;
    engine.db().replace_assembly_slots(&new_commit_id, &slot_rows)?;

    // Persist composition sync state (storing generatedPaths so next sync avoids false conflicts)
    let sync_msg = if ctx.blend_needs_desktop_warning {
        format!(
            "已同步 {}@{} ({})；检测到 .blend 需在桌面端重建",
            ctx.comp.base_branch_name,
            base_label,
            ctx.effective_compose_mode.as_str()
        )
    } else {
        format!(
            "已同步 {}@{} ({})",
            ctx.comp.base_branch_name,
            base_label,
            ctx.effective_compose_mode.as_str()
        )
    };
    let report = json!({
        "effectiveComposeMode": ctx.effective_compose_mode.as_str(),
        "baseCommitId": new_base_commit_id,
        "baseLabel": base_label,
        "generatedPaths": generated_paths,
        "resolvedConflicts": resolved_choices,
        "blendNeedsDesktopRebuild": ctx.blend_needs_desktop_warning,
        "exactRestoreAttempted": exact_restore_attempted,
        "exactRestoreVerified": exact_restore_verified,
        "sourceBlake3": source_blake3,
        "outputBlake3": output_blake3,
        "fallbackToFreeCompose": fallback_to_free_compose,
        "fallbackReason": fallback_reason,
        "preservedExtraAssets": preserved_extra_assets,
        "preservedDocFiles": preserved_doc_files,
        "pruneSummary": prune_summary_json,
        "consistencyReport": consistency_report,
        "warnings": warnings,
        "syncedAt": Utc::now().to_rfc3339(),
    });
    engine.update_branch_composition_sync_state(
        &ctx.comp.id,
        Some(&new_base_commit_id),
        Some(&new_commit_id),
        "synced",
        &sync_msg,
        Some(&report),
    )?;

    // Cascade to downstream auto_sync = true dependents (cycle-guarded)
    let mut cascaded_outcomes = Vec::new();
    if req.cascade_auto_sync && depth < MAX_CASCADE_DEPTH {
        let prop = propagate_branch_sync_inner(
            engine,
            settings,
            runtime_mode,
            &ctx.comp.asset_id,
            &ctx.comp.branch_name,
            PropagateBranchSyncRequest {
                base_branch_name: ctx.comp.branch_name.clone(),
                composition_ids: None,
                only_auto_sync: true,
                allow_texture_rewrite: req.allow_texture_rewrite.unwrap_or(true),
                message: None,
            },
            visited,
            depth + 1,
        )?;
        cascaded_outcomes = prop.outcomes;
    }

    Ok(BranchSyncResultHttpResponse {
        inner: BranchSyncResult {
            composition_id: ctx.comp.id,
            asset_id: ctx.comp.asset_id,
            branch_name: ctx.comp.branch_name,
            status: "synced".to_string(),
            effective_compose_mode: ctx.effective_compose_mode,
            commit: Some(final_commit),
            branch_ref: Some(commit_res.branch_ref),
            requires_desktop_rebuild: false,
            conflict_count: 0,
            warnings,
            message: sync_msg,
            cascaded_outcomes,
        },
        exact_restore_attempted,
        exact_restore_verified,
        source_blake3,
        output_blake3,
        fallback_to_free_compose,
        fallback_reason,
        preserved_extra_assets,
        preserved_doc_files,
        consistency_report,
    })
}

fn apply_local_overlays(
    entry_map: &mut BTreeMap<String, SynthesizedCommitEntry>,
    local_overlay_paths: &BTreeMap<String, VersionFile>,
    conflict_ci: &HashSet<String>,
    resolved_choices: &HashMap<String, String>,
) {
    for (rel, vf) in local_overlay_paths {
        let ci = norm_rel_ci(rel);
        if conflict_ci.contains(&ci) {
            if resolved_choices.get(&ci).map(String::as_str) != Some("branch") {
                continue;
            }
        }
        upsert_entry_ci(
            entry_map,
            SynthesizedCommitEntry {
                rel_path: rel.clone(),
                role: vf.role,
                source: CommitEntrySource::ExistingHash {
                    blake3_hash: vf.blake3_hash.clone(),
                    raw_size: vf.raw_size,
                },
            },
        );
    }
}

pub fn propagate_branch_sync_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    runtime_mode: &str,
    base_asset_id_or_variant: &str,
    req: PropagateBranchSyncRequest,
) -> Result<PropagateSyncResponse, ApiError> {
    let mut visited = HashSet::new();
    propagate_branch_sync_inner(
        engine,
        settings,
        runtime_mode,
        base_asset_id_or_variant,
        &req.base_branch_name.clone(),
        req,
        &mut visited,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn propagate_branch_sync_inner(
    engine: &VaultEngine,
    settings: &AppSettings,
    runtime_mode: &str,
    base_asset_id_or_variant: &str,
    base_branch_name: &str,
    req: PropagateBranchSyncRequest,
    visited: &mut HashSet<String>,
    start_depth: usize,
) -> Result<PropagateSyncResponse, ApiError> {
    let (base_asset_id, _) = engine.db().resolve_asset_ids(base_asset_id_or_variant)?;
    let clean_base_branch = {
        let b = base_branch_name.trim();
        if b.is_empty() {
            vault_core::DEFAULT_BRANCH.to_string()
        } else {
            b.to_string()
        }
    };
    let base_commit_id = engine
        .db()
        .get_ref(&base_asset_id, RefKind::Branch, &clean_base_branch)?
        .map(|r| r.target_version_id);

    let filter_ids: Option<HashSet<String>> = req
        .composition_ids
        .as_ref()
        .map(|list| list.iter().cloned().collect());

    let mut queue: VecDeque<(String, String, usize)> = VecDeque::new();
    queue.push_back((base_asset_id.clone(), clean_base_branch.clone(), start_depth));

    let mut outcomes: Vec<PropagateSyncItemOutcome> = Vec::new();
    let mut synced_count = 0u64;
    let mut skipped_count = 0u64;
    let mut conflict_count = 0u64;
    let mut needs_desktop_count = 0u64;
    let mut error_count = 0u64;

    while let Some((cur_base_aid, cur_base_branch, depth)) = queue.pop_front() {
        if depth > MAX_CASCADE_DEPTH {
            continue;
        }
        let dependents =
            engine.list_dependent_branch_compositions(&cur_base_aid, Some(&cur_base_branch))?;
        for dep in dependents {
            if let Some(ref allow) = filter_ids {
                if depth == start_depth && !allow.contains(&dep.composition_id) {
                    continue;
                }
            }
            if !visited.insert(dep.composition_id.clone()) {
                continue;
            }
            if dep.branch_role == BranchRole::ExportShadow {
                skipped_count += 1;
                outcomes.push(PropagateSyncItemOutcome {
                    composition_id: dep.composition_id,
                    asset_id: dep.asset_id,
                    asset_name: dep.asset_name,
                    branch_name: dep.branch_name,
                    status: "skipped".to_string(),
                    new_commit_id: None,
                    new_version_label: None,
                    conflict_count: 0,
                    message: "PMX 导出影子分支禁止自动覆盖（源工程已更新·待重导 PMX）".to_string(),
                });
                continue;
            }
            if req.only_auto_sync && !dep.auto_sync {
                skipped_count += 1;
                outcomes.push(PropagateSyncItemOutcome {
                    composition_id: dep.composition_id,
                    asset_id: dep.asset_id,
                    asset_name: dep.asset_name,
                    branch_name: dep.branch_name,
                    status: "skipped".to_string(),
                    new_commit_id: None,
                    new_version_label: None,
                    conflict_count: 0,
                    message: "未开启 autoSync，跳过自动同步".to_string(),
                });
                continue;
            }
            if dep.drift_status == BranchDriftStatus::UpToDate {
                skipped_count += 1;
                outcomes.push(PropagateSyncItemOutcome {
                    composition_id: dep.composition_id,
                    asset_id: dep.asset_id,
                    asset_name: dep.asset_name,
                    branch_name: dep.branch_name,
                    status: "skipped".to_string(),
                    new_commit_id: None,
                    new_version_label: None,
                    conflict_count: 0,
                    message: "已是最新状态".to_string(),
                });
                continue;
            }

            let sync_res = execute_branch_sync_inner(
                engine,
                settings,
                runtime_mode,
                &dep.composition_id,
                ExecuteBranchSyncRequest {
                    resolutions: HashMap::new(),
                    override_compose_mode: None,
                    override_recipe: None,
                    message: req.message.clone(),
                    version_label: None,
                    allow_texture_rewrite: Some(req.allow_texture_rewrite),
                    cascade_auto_sync: false, // We handle BFS queue cleanly right here
                },
                visited,
                depth,
            );

            match sync_res {
                Ok(res_wrap) => {
                    let res = res_wrap.inner;
                    let (new_cid, new_lbl) = res
                        .commit
                        .as_ref()
                        .map(|c| (Some(c.id.clone()), Some(c.version_label.clone())))
                        .unwrap_or((None, None));
                    match res.status.as_str() {
                        "synced" => {
                            synced_count += 1;
                            if depth < MAX_CASCADE_DEPTH {
                                queue.push_back((
                                    dep.asset_id.clone(),
                                    dep.branch_name.clone(),
                                    depth + 1,
                                ));
                            }
                        }
                        "conflict" => conflict_count += 1,
                        "needs_desktop_rebuild" => needs_desktop_count += 1,
                        _ => error_count += 1,
                    }
                    outcomes.push(PropagateSyncItemOutcome {
                        composition_id: dep.composition_id,
                        asset_id: dep.asset_id,
                        asset_name: dep.asset_name,
                        branch_name: dep.branch_name,
                        status: res.status,
                        new_commit_id: new_cid,
                        new_version_label: new_lbl,
                        conflict_count: res.conflict_count,
                        message: res.message,
                    });
                }
                Err(err) => {
                    error_count += 1;
                    let _ = engine.update_branch_composition_sync_state(
                        &dep.composition_id,
                        dep.last_synced_base_commit_id.as_deref(),
                        dep.branch_head_commit_id.as_deref(),
                        "error",
                        &err.message,
                        None,
                    );
                    outcomes.push(PropagateSyncItemOutcome {
                        composition_id: dep.composition_id,
                        asset_id: dep.asset_id,
                        asset_name: dep.asset_name,
                        branch_name: dep.branch_name,
                        status: "error".to_string(),
                        new_commit_id: None,
                        new_version_label: None,
                        conflict_count: 0,
                        message: err.message,
                    });
                }
            }
        }
    }

    Ok(PropagateSyncResponse {
        base_asset_id,
        base_branch_name: clean_base_branch,
        base_commit_id,
        total_dependents: outcomes.len() as u64,
        synced_count,
        skipped_count,
        conflict_count,
        needs_desktop_count,
        error_count,
        outcomes,
    })
}

/// Non-fatal helper invoked after a branch advances (e.g. `create_commit_v2`, `create_version`,
/// `commit_merge_v2`, `submit_workspace_changes_local_v2`).
/// Never fails the parent commit if a dependent has conflicts or requires desktop Blender rebuild.
pub fn try_auto_propagate_after_commit(
    engine: &VaultEngine,
    settings: &AppSettings,
    base_asset_id: &str,
    base_branch_name: &str,
) -> Option<PropagateSyncResponse> {
    let dependents = engine
        .list_dependent_branch_compositions(base_asset_id, Some(base_branch_name))
        .ok()?;
    if dependents.is_empty() {
        return None;
    }
    match propagate_branch_sync_v2(
        engine,
        settings,
        "headless",
        base_asset_id,
        PropagateBranchSyncRequest {
            base_branch_name: base_branch_name.to_string(),
            composition_ids: None,
            only_auto_sync: true,
            allow_texture_rewrite: true,
            message: None,
        },
    ) {
        Ok(resp) => Some(resp),
        Err(err) => {
            tracing::warn!(
                "Non-fatal auto-propagation error for {base_asset_id}:{base_branch_name}: {}",
                err.message
            );
            None
        }
    }
}

fn validate_commit_belongs_to_asset(
    engine: &VaultEngine,
    commit_id: &str,
    expected_asset_id: &str,
    label: &str,
) -> Result<vault_core::Version, ApiError> {
    let ver = engine
        .db()
        .get_version(commit_id)
        .map_err(|_| ApiError::bad_request(format!("{label}不存在: {commit_id}")))?;
    let (owner_asset_id, _) = engine.db().resolve_asset_ids(&ver.variant_id)?;
    if owner_asset_id != expected_asset_id {
        return Err(ApiError::bad_request(format!(
            "{label} '{commit_id}' 不属于目标资产 '{expected_asset_id}'"
        )));
    }
    Ok(ver)
}

pub fn mark_shadow_synced_v2(
    engine: &VaultEngine,
    comp_id: &str,
    req: MarkShadowSyncedRequest,
) -> Result<BranchCompositionSummary, ApiError> {
    let (comp, _) = engine
        .get_branch_composition(comp_id)?
        .ok_or_else(|| ApiError::not_found(format!("Branch composition not found: {comp_id}")))?;
    if comp.branch_role != BranchRole::ExportShadow {
        return Err(ApiError::bad_request(
            "Only export_shadow branch compositions support mark-synced",
        ));
    }

    let source_commit_id = req
        .source_commit_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            engine
                .db()
                .get_ref(&comp.base_asset_id, RefKind::Branch, &comp.base_branch_name)
                .ok()
                .flatten()
                .map(|r| r.target_version_id)
        })
        .ok_or_else(|| {
            ApiError::bad_request(format!(
                "上游源工程分支 '{}:{}' 尚无提交，请显式指定 sourceCommitId",
                comp.base_asset_id, comp.base_branch_name
            ))
        })?;

    let shadow_commit_id = req
        .shadow_commit_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            engine
                .db()
                .get_ref(&comp.asset_id, RefKind::Branch, &comp.branch_name)
                .ok()
                .flatten()
                .map(|r| r.target_version_id)
        })
        .ok_or_else(|| {
            ApiError::bad_request(format!(
                "PMX 影子分支 '{}:{}' 尚无提交，请先提交 PMX 快照或显式指定 shadowCommitId",
                comp.asset_id, comp.branch_name
            ))
        })?;

    let src_ver =
        validate_commit_belongs_to_asset(engine, &source_commit_id, &comp.base_asset_id, "源工程提交")?;
    let shadow_ver =
        validate_commit_belongs_to_asset(engine, &shadow_commit_id, &comp.asset_id, "影子分支提交")?;

    if shadow_ver.id == src_ver.id {
        return Err(ApiError::bad_request(
            "PMX 影子分支提交不能与源工程提交相同，请先在影子分支提交重导后的 PMX 快照再登记对齐",
        ));
    }

    let dep = DependencyRecord {
        id: Uuid::new_v4().to_string(),
        owner_commit_id: shadow_ver.id.clone(),
        target_asset_id: comp.base_asset_id.clone(),
        target_commit_id: src_ver.id.clone(),
        role: "exported_from".to_string(),
        required: false,
        rel_path_override: None,
        notes: format!("{}@{}", comp.base_branch_name, src_ver.version_label),
    };
    engine.upsert_commit_dependency_by_role(&shadow_ver.id, "exported_from", &dep)?;

    let sync_msg = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            format!(
                "已登记重导并对齐源工程 {}@{} → {}",
                comp.base_branch_name, src_ver.version_label, shadow_ver.version_label
            )
        });
    let report = json!({
        "mode": "export_shadow_mark_synced",
        "sourceCommitId": src_ver.id,
        "sourceVersionLabel": src_ver.version_label,
        "shadowCommitId": shadow_ver.id,
        "shadowVersionLabel": shadow_ver.version_label,
        "markedAt": Utc::now().to_rfc3339(),
    });
    engine.update_branch_composition_sync_state(
        &comp.id,
        Some(&src_ver.id),
        Some(&shadow_ver.id),
        "synced",
        &sync_msg,
        Some(&report),
    )?;

    Ok(engine.get_branch_composition_summary(&comp.id)?)
}

/// Optional commit hook for PMX export shadow branches:
/// ONLY advances `last_synced_base_commit_id` & writes `exported_from` when `mark_shadow_synced == true`.
pub fn try_mark_shadow_synced_on_commit(
    engine: &VaultEngine,
    asset_id: &str,
    branch_name: &str,
    shadow_commit_id: &str,
    mark_shadow_synced: bool,
    synced_source_commit_id: Option<String>,
) {
    if !mark_shadow_synced {
        return;
    }
    let Ok(comps) = engine.db().list_branch_compositions_for_asset(asset_id) else {
        return;
    };
    let Some((comp, _)) = comps
        .into_iter()
        .find(|(c, _)| c.branch_name == branch_name && c.branch_role == BranchRole::ExportShadow)
    else {
        return;
    };
    if let Err(err) = mark_shadow_synced_v2(
        engine,
        &comp.id,
        MarkShadowSyncedRequest {
            source_commit_id: synced_source_commit_id,
            shadow_commit_id: Some(shadow_commit_id.to_string()),
            message: Some("随新快照自动登记重导并对齐源版本".to_string()),
        },
    ) {
        tracing::warn!(
            "Non-fatal mark_shadow_synced_on_commit error for {asset_id}:{branch_name}: {}",
            err.message
        );
    }
}
