use crate::archive_reader::is_archived_file_available;
use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{
    AssetGraphResponse, BranchCompositionRecord, BranchCompositionSlotRecord,
    BranchCompositionSlotSummary, BranchCompositionSummary, BranchDriftStatus, BranchRole,
    BranchSlotSourceKind, BranchSlotTrackingMode, CommitGraphNode, CommitManifestResponse,
    CreateCommitV2Input, CreateCommitV2Result, DependentBranchSummary, FileRole,
    ManifestFileEntry, MergeAutoFileItem, MergeCommitInput, MergeCommitResult, MergeConflictItem,
    MergePreviewResponse, RefKind, RefRecord, SnapshotFileInput, SourceType, Version, VersionFile,
};
use crate::versioning::{normalize_rel_path, suggest_next_label, DEFAULT_BRANCH, SAFETY_BACKUP_BRANCH};
use chrono::Utc;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// Validates a branch or tag ref name (allows Chinese & hierarchical `/`, rejects traversal/reserved names).
pub fn validate_ref_name(name: &str) -> VaultResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(VaultError::InvalidArgument(
            "Ref name cannot be empty".to_string(),
        ));
    }
    if trimmed.len() > 128 {
        return Err(VaultError::InvalidArgument(
            "Ref name exceeds 128 characters".to_string(),
        ));
    }
    if trimmed.starts_with('/')
        || trimmed.ends_with('/')
        || trimmed.contains("//")
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid ref name '{trimmed}': cannot contain '..', '\\', control chars, or leading/trailing '/'"
        )));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "head" || lower == SAFETY_BACKUP_BRANCH {
        return Err(VaultError::InvalidArgument(format!(
            "Ref name '{trimmed}' is reserved"
        )));
    }
    Ok(trimmed.to_string())
}

/// Resolves `(asset_id, variant_id)` from either an asset ID or legacy variant ID.
pub fn resolve_asset_and_variant(db: &VaultDb, id_or_variant: &str) -> VaultResult<(String, String)> {
    let (asset_id, legacy_variant_id) = db.resolve_asset_ids(id_or_variant)?;
    let variant_id = legacy_variant_id.ok_or_else(|| {
        VaultError::InvalidArgument(format!(
            "Asset {asset_id} does not have an associated variant storage binding"
        ))
    })?;
    Ok((asset_id, variant_id))
}

/// Creates a lightweight branch or tag pointer referencing `from_commit_id` (0 bytes new model payload).
pub fn create_ref(
    db: &VaultDb,
    asset_id_or_variant: &str,
    kind: RefKind,
    name: &str,
    from_commit_id: &str,
    is_protected: bool,
) -> VaultResult<RefRecord> {
    let (asset_id, variant_id) = resolve_asset_and_variant(db, asset_id_or_variant)?;
    let clean_name = validate_ref_name(name)?;

    // Verify commit exists and belongs to this asset
    let commit = db.get_version(from_commit_id)?;
    if commit.variant_id != variant_id {
        return Err(VaultError::InvalidArgument(format!(
            "Commit {from_commit_id} does not belong to asset {asset_id}"
        )));
    }

    if db.get_ref(&asset_id, kind, &clean_name)?.is_some() {
        return Err(VaultError::Conflict(format!(
            "{} '{}' already exists on this asset",
            kind.as_str(),
            clean_name
        )));
    }

    let protect = is_protected || (kind == RefKind::Tag && commit.is_release);
    db.insert_ref_record(
        &asset_id,
        kind,
        &clean_name,
        &commit.id,
        protect,
        "create_ref",
    )
}

/// Deletes a branch or tag pointer only (refuses protected refs; preserves all commits & other refs).
/// If the deleted branch's tip was the variant's `active_version_id`, retargets `active_version_id`
/// to the `main` branch tip (or another surviving branch tip, or `None` if no branches remain) so
/// deleted branches don't stay pinned as dangling active versions in GC.
pub fn delete_ref(
    db: &VaultDb,
    asset_id_or_variant: &str,
    kind: RefKind,
    name: &str,
) -> VaultResult<()> {
    let (asset_id, variant_id) = resolve_asset_and_variant(db, asset_id_or_variant)?;
    let clean_name = name.trim();
    if kind == RefKind::Branch && clean_name == DEFAULT_BRANCH {
        return Err(VaultError::ProtectedRef(
            "Default branch 'main' cannot be deleted".to_string(),
        ));
    }
    let old_target = db
        .get_ref(&asset_id, kind, clean_name)?
        .map(|r| r.target_version_id);
    db.delete_ref_record(&asset_id, kind, clean_name)?;

    if kind == RefKind::Branch {
        let _ = db.delete_branch_composition_by_branch(&asset_id, clean_name);
        if let (Some(old_tid), Ok(variant)) = (old_target, db.get_variant(&variant_id)) {
            if variant.active_version_id.as_deref() == Some(old_tid.as_str()) {
                let remaining_refs = db.list_refs(&asset_id)?;
                let next_active = remaining_refs
                    .iter()
                    .find(|r| r.kind == RefKind::Branch && r.name == DEFAULT_BRANCH)
                    .or_else(|| remaining_refs.iter().find(|r| r.kind == RefKind::Branch))
                    .map(|r| r.target_version_id.clone());
                let _ = db.update_variant_active_version(
                    &variant_id,
                    next_active.as_deref(),
                    None,
                    None,
                );
            }
        }
    }
    Ok(())
}

/// Returns the full asset DAG graph (asset metadata, explicit branch/tag refs, and commits with parents[]).
pub fn get_asset_graph(
    db: &VaultDb,
    cas: &CasStore,
    asset_id_or_variant: &str,
) -> VaultResult<AssetGraphResponse> {
    let (asset_id, variant_id) = resolve_asset_and_variant(db, asset_id_or_variant)?;
    let asset = db.get_asset_record(&asset_id)?;
    let refs = db.list_refs(&asset_id)?;
    let versions = db.list_versions(&variant_id)?;

    let mut branch_pins_by_ver: HashMap<String, Vec<String>> = HashMap::new();
    let mut tag_pins_by_ver: HashMap<String, Vec<String>> = HashMap::new();
    for r in &refs {
        match r.kind {
            RefKind::Branch => branch_pins_by_ver
                .entry(r.target_version_id.clone())
                .or_default()
                .push(r.name.clone()),
            RefKind::Tag => tag_pins_by_ver
                .entry(r.target_version_id.clone())
                .or_default()
                .push(r.name.clone()),
        }
    }

    let mut parents_by_ver = db.list_commit_parents_for_variant(&variant_id)?;
    let mut hashes_by_ver = db.list_version_file_hashes_for_variant(&variant_id)?;
    let mut availability_cache: HashMap<String, bool> = HashMap::new();

    let mut commits = Vec::with_capacity(versions.len());
    for v in versions {
        let mut parents = parents_by_ver.remove(&v.id).unwrap_or_default();
        if parents.is_empty() {
            if let Some(ref p) = v.parent_version_id {
                parents.push(p.clone());
            }
        }
        let file_hashes = hashes_by_ver.remove(&v.id).unwrap_or_default();
        let availability = if !v.sync_state.is_complete() {
            v.sync_state.as_str().to_string()
        } else if file_hashes.is_empty() {
            "archived".to_string()
        } else if file_hashes.iter().all(|h| {
            *availability_cache
                .entry(h.clone())
                .or_insert_with(|| is_archived_file_available(db, cas, h))
        }) {
            "archived".to_string()
        } else {
            "missing_blobs".to_string()
        };

        let branch_pins = branch_pins_by_ver.remove(&v.id).unwrap_or_default();
        let tag_pins = tag_pins_by_ver.remove(&v.id).unwrap_or_default();

        commits.push(CommitGraphNode {
            id: v.id,
            asset_id: asset_id.clone(),
            variant_id: v.variant_id,
            parents,
            branch_name: v.branch_name,
            version_label: v.version_label,
            message: v.message,
            is_release: v.is_release,
            source_type: v.source_type,
            source_ref: v.source_ref,
            thumbnail_path: v.thumbnail_path,
            total_raw_size: v.total_raw_size,
            total_stored_size: v.total_stored_size,
            file_count: v.file_count,
            pmx_stats: v.pmx_stats,
            branch_pins,
            tag_pins,
            availability,
            created_at: v.created_at,
            sync_state: v.sync_state,
            origin_node_id: v.origin_node_id,
            origin_node_name: v.origin_node_name,
            uploaded_files: v.uploaded_files,
            total_files: v.total_files,
            uploaded_bytes: v.uploaded_bytes,
            total_bytes: v.total_bytes,
            sync_updated_at: v.sync_updated_at,
        });
    }

    let branch_compositions = list_branch_compositions_with_drift(db, &asset_id)?;
    let dependent_branches = list_dependent_branches_with_drift(db, &asset_id, None)?;

    Ok(AssetGraphResponse {
        asset,
        refs,
        commits,
        branch_compositions,
        dependent_branches,
    })
}

/// Computes live drift status and enriched slot metadata for a single `branch_compositions` row.
pub fn build_branch_composition_summary(
    db: &VaultDb,
    comp: &BranchCompositionRecord,
    slots: &[BranchCompositionSlotRecord],
) -> VaultResult<BranchCompositionSummary> {
    let branch_ref = db.get_ref(&comp.asset_id, RefKind::Branch, &comp.branch_name)?;
    let branch_head_commit_id = branch_ref.as_ref().map(|r| r.target_version_id.clone());
    let branch_head_label = branch_head_commit_id
        .as_deref()
        .and_then(|cid| db.get_version(cid).ok())
        .map(|v| v.version_label);

    let (base_asset_name, base_asset_exists) = match db.get_asset_record(&comp.base_asset_id) {
        Ok(a) => (a.name, true),
        Err(_) => (comp.base_asset_id.clone(), false),
    };
    let base_ref = if base_asset_exists {
        db.get_ref(&comp.base_asset_id, RefKind::Branch, &comp.base_branch_name)?
    } else {
        None
    };
    let base_missing = !base_asset_exists || base_ref.is_none();
    let base_head_commit_id = base_ref.as_ref().map(|r| r.target_version_id.clone());
    let base_head_label = base_head_commit_id
        .as_deref()
        .and_then(|cid| db.get_version(cid).ok())
        .map(|v| v.version_label);
    let last_synced_base_label = comp
        .last_synced_base_commit_id
        .as_deref()
        .and_then(|cid| db.get_version(cid).ok())
        .map(|v| v.version_label);

    let base_updated = base_head_commit_id.is_some()
        && comp.last_synced_base_commit_id != base_head_commit_id;

    // Load recorded assembly_slots & part_slot dependencies from last_synced_branch_commit_id
    let (recorded_asm_slots, recorded_deps) = if let Some(ref synced_bid) =
        comp.last_synced_branch_commit_id
    {
        (
            db.list_assembly_slots(synced_bid).unwrap_or_default(),
            db.list_commit_dependencies(synced_bid).unwrap_or_default(),
        )
    } else {
        (Vec::new(), Vec::new())
    };

    let mut slot_summaries = Vec::with_capacity(slots.len());
    let mut outdated_slots = Vec::new();
    let mut any_slot_missing = false;
    let mut any_slot_outdated = false;

    for s in slots {
        let mut target_asset_name: Option<String> = None;
        let mut current_head_commit_id: Option<String> = None;
        let mut current_head_label: Option<String> = None;
        let mut last_synced_commit_id: Option<String> = None;
        let mut missing = false;
        let mut outdated = false;

        match s.source_kind {
            BranchSlotSourceKind::PartAsset => {
                if let Some(ref tid) = s.target_asset_id {
                    match db.get_asset_record(tid) {
                        Ok(pa) => {
                            target_asset_name = Some(pa.name);
                            last_synced_commit_id = recorded_asm_slots
                                .iter()
                                .find(|a| {
                                    a.target_asset_id == *tid
                                        && a.slot == s.slot
                                        && a.ordinal == s.ordinal
                                })
                                .or_else(|| {
                                    recorded_asm_slots
                                        .iter()
                                        .find(|a| a.target_asset_id == *tid && a.slot == s.slot)
                                })
                                .or_else(|| {
                                    recorded_asm_slots.iter().find(|a| a.target_asset_id == *tid)
                                })
                                .map(|a| a.target_commit_id.clone())
                                .or_else(|| {
                                    recorded_deps
                                        .iter()
                                        .find(|d| {
                                            d.role == "part_slot" && d.target_asset_id == *tid
                                        })
                                        .map(|d| d.target_commit_id.clone())
                                })
                                .or_else(|| {
                                    if comp.last_synced_branch_commit_id.is_some()
                                        && s.tracking_mode == BranchSlotTrackingMode::FollowBranch
                                    {
                                        s.pinned_commit_id.clone()
                                    } else {
                                        None
                                    }
                                });

                            match s.tracking_mode {
                                BranchSlotTrackingMode::FollowBranch => {
                                    let target_branch =
                                        s.target_branch_name.as_deref().unwrap_or(DEFAULT_BRANCH);
                                    if let Some(tref) =
                                        db.get_ref(tid, RefKind::Branch, target_branch)?
                                    {
                                        current_head_label = db
                                            .get_version(&tref.target_version_id)
                                            .ok()
                                            .map(|v| v.version_label);
                                        current_head_commit_id = Some(tref.target_version_id);
                                        if s.enabled
                                            && last_synced_commit_id != current_head_commit_id
                                        {
                                            outdated = true;
                                        }
                                    } else {
                                        missing = true;
                                    }
                                }
                                BranchSlotTrackingMode::PinnedCommit => {
                                    if let Some(ref pid) = s.pinned_commit_id {
                                        match db.get_version(pid) {
                                            Ok(pv) => {
                                                current_head_commit_id = Some(pv.id);
                                                current_head_label = Some(pv.version_label);
                                                if s.enabled
                                                    && comp.last_synced_branch_commit_id.is_some()
                                                    && last_synced_commit_id
                                                        != current_head_commit_id
                                                {
                                                    outdated = true;
                                                }
                                            }
                                            Err(_) => {
                                                missing = true;
                                            }
                                        }
                                    } else {
                                        missing = true;
                                    }
                                }
                            }
                        }
                        Err(_) => {
                            missing = true;
                        }
                    }
                } else {
                    missing = true;
                }
            }
            BranchSlotSourceKind::PartOccurrence => {
                if let Some(ref occ_id) = s.part_occurrence_id {
                    if !db.part_occurrence_exists(occ_id)? {
                        missing = true;
                    }
                } else {
                    missing = true;
                }
            }
            BranchSlotSourceKind::BranchOverlay => {}
        }

        if s.enabled && missing {
            any_slot_missing = true;
        }
        if s.enabled && outdated {
            any_slot_outdated = true;
            if !outdated_slots.contains(&s.slot) {
                outdated_slots.push(s.slot.clone());
            }
        }

        slot_summaries.push(BranchCompositionSlotSummary {
            id: s.id.clone(),
            slot: s.slot.clone(),
            ordinal: s.ordinal,
            source_kind: s.source_kind,
            target_asset_id: s.target_asset_id.clone(),
            target_asset_name,
            target_branch_name: s.target_branch_name.clone(),
            tracking_mode: s.tracking_mode,
            pinned_commit_id: s.pinned_commit_id.clone(),
            current_head_commit_id,
            current_head_label,
            last_synced_commit_id,
            part_occurrence_id: s.part_occurrence_id.clone(),
            overlay_paths: s.overlay_paths.clone(),
            strip_base_materials: s.strip_base_materials.clone(),
            allow_texture_rewrite: s.allow_texture_rewrite,
            enabled: s.enabled,
            notes: s.notes.clone(),
            outdated,
            missing,
        });
    }

    let effective_auto_sync = if comp.branch_role == BranchRole::ExportShadow {
        false
    } else {
        comp.auto_sync
    };

    let drift_status = if comp.branch_role == BranchRole::ExportShadow {
        if base_missing {
            BranchDriftStatus::UpstreamMissing
        } else if base_updated {
            BranchDriftStatus::BaseUpdated
        } else {
            BranchDriftStatus::UpToDate
        }
    } else if base_missing || any_slot_missing {
        BranchDriftStatus::UpstreamMissing
    } else if comp.last_sync_status == "conflict" {
        BranchDriftStatus::Conflict
    } else if comp.last_sync_status == "needs_desktop_rebuild" {
        BranchDriftStatus::NeedsDesktopRebuild
    } else if base_updated && any_slot_outdated {
        BranchDriftStatus::BothUpdated
    } else if base_updated {
        BranchDriftStatus::BaseUpdated
    } else if any_slot_outdated {
        BranchDriftStatus::PartUpdated
    } else {
        BranchDriftStatus::UpToDate
    };

    Ok(BranchCompositionSummary {
        id: comp.id.clone(),
        asset_id: comp.asset_id.clone(),
        branch_name: comp.branch_name.clone(),
        branch_head_commit_id,
        branch_head_label,
        base_asset_id: comp.base_asset_id.clone(),
        base_asset_name,
        base_branch_name: comp.base_branch_name.clone(),
        base_head_commit_id,
        base_head_label,
        last_synced_base_commit_id: comp.last_synced_base_commit_id.clone(),
        last_synced_base_label,
        last_synced_branch_commit_id: comp.last_synced_branch_commit_id.clone(),
        branch_role: comp.branch_role,
        compose_mode: comp.compose_mode,
        recipe: comp.recipe.clone(),
        auto_sync: effective_auto_sync,
        preserve_local_overlays: comp.preserve_local_overlays,
        drift_status,
        outdated_slots,
        last_sync_status: comp.last_sync_status.clone(),
        last_sync_message: comp.last_sync_message.clone(),
        last_sync_report: comp.last_sync_report.clone(),
        slots: slot_summaries,
        created_at: comp.created_at.clone(),
        updated_at: comp.updated_at.clone(),
    })
}

/// Computes a lightweight dependent branch summary with live drift status.
pub fn build_dependent_branch_summary(
    db: &VaultDb,
    comp: &BranchCompositionRecord,
    slots: &[BranchCompositionSlotRecord],
) -> VaultResult<DependentBranchSummary> {
    let full = build_branch_composition_summary(db, comp, slots)?;
    let asset_name = db
        .get_asset_record(&comp.asset_id)
        .map(|a| a.name)
        .unwrap_or_else(|_| comp.asset_id.clone());
    Ok(DependentBranchSummary {
        composition_id: full.id,
        asset_id: full.asset_id.clone(),
        asset_name,
        branch_name: full.branch_name,
        branch_head_commit_id: full.branch_head_commit_id,
        branch_head_label: full.branch_head_label,
        base_asset_id: full.base_asset_id.clone(),
        base_branch_name: full.base_branch_name,
        last_synced_base_commit_id: full.last_synced_base_commit_id,
        last_synced_base_label: full.last_synced_base_label,
        branch_role: full.branch_role,
        compose_mode: full.compose_mode,
        auto_sync: full.auto_sync,
        drift_status: full.drift_status,
        outdated_slots: full.outdated_slots,
        slot_count: slots.len() as u64,
        last_sync_status: full.last_sync_status,
        last_sync_message: full.last_sync_message,
        is_cross_asset: full.asset_id != full.base_asset_id,
        updated_at: full.updated_at,
    })
}

pub fn get_branch_composition_summary(
    db: &VaultDb,
    composition_id: &str,
) -> VaultResult<BranchCompositionSummary> {
    let (comp, slots) = db
        .get_branch_composition(composition_id)?
        .ok_or_else(|| {
            VaultError::NotFound(format!("Branch composition not found: {composition_id}"))
        })?;
    build_branch_composition_summary(db, &comp, &slots)
}

pub fn list_branch_compositions_with_drift(
    db: &VaultDb,
    asset_id_or_variant: &str,
) -> VaultResult<Vec<BranchCompositionSummary>> {
    let rows = db.list_branch_compositions_for_asset(asset_id_or_variant)?;
    let mut out = Vec::with_capacity(rows.len());
    for (comp, slots) in rows {
        out.push(build_branch_composition_summary(db, &comp, &slots)?);
    }
    Ok(out)
}

pub fn list_dependent_branches_with_drift(
    db: &VaultDb,
    base_asset_id_or_variant: &str,
    base_branch_name: Option<&str>,
) -> VaultResult<Vec<DependentBranchSummary>> {
    let rows = db.list_dependent_branch_compositions(base_asset_id_or_variant, base_branch_name)?;
    let mut out = Vec::with_capacity(rows.len());
    for (comp, slots) in rows {
        out.push(build_dependent_branch_summary(db, &comp, &slots)?);
    }
    Ok(out)
}

/// Builds a deterministic single commit node for responses.
pub fn build_commit_graph_node(
    db: &VaultDb,
    cas: &CasStore,
    asset_id: &str,
    version_id: &str,
) -> VaultResult<CommitGraphNode> {
    let v = db.get_version(version_id)?;
    let parents = db.list_commit_parents(&v.id)?;
    let refs = db.list_refs(asset_id)?;
    let mut branch_pins = Vec::new();
    let mut tag_pins = Vec::new();
    for r in refs {
        if r.target_version_id == v.id {
            match r.kind {
                RefKind::Branch => branch_pins.push(r.name),
                RefKind::Tag => tag_pins.push(r.name),
            }
        }
    }
    let files = db.list_version_files(&v.id)?;
    let mut availability_cache: HashMap<String, bool> = HashMap::new();
    let availability = if !v.sync_state.is_complete() {
        v.sync_state.as_str().to_string()
    } else if files.iter().all(|f| {
        *availability_cache
            .entry(f.blake3_hash.clone())
            .or_insert_with(|| is_archived_file_available(db, cas, &f.blake3_hash))
    }) {
        "archived".to_string()
    } else {
        "missing_blobs".to_string()
    };

    Ok(CommitGraphNode {
        id: v.id,
        asset_id: asset_id.to_string(),
        variant_id: v.variant_id,
        parents,
        branch_name: v.branch_name,
        version_label: v.version_label,
        message: v.message,
        is_release: v.is_release,
        source_type: v.source_type,
        source_ref: v.source_ref,
        thumbnail_path: v.thumbnail_path,
        total_raw_size: v.total_raw_size,
        total_stored_size: v.total_stored_size,
        file_count: v.file_count,
        pmx_stats: v.pmx_stats,
        branch_pins,
        tag_pins,
        availability,
        created_at: v.created_at,
        sync_state: v.sync_state,
        origin_node_id: v.origin_node_id,
        origin_node_name: v.origin_node_name,
        uploaded_files: v.uploaded_files,
        total_files: v.total_files,
        uploaded_bytes: v.uploaded_bytes,
        total_bytes: v.total_bytes,
        sync_updated_at: v.sync_updated_at,
    })
}

/// Pre-staged M3 file ready for fast SQLite commit in `commit_staged_v2`.
#[derive(Debug, Clone)]
pub struct StagedCommitV2File {
    pub item: SnapshotFileInput,
    pub staged: crate::storage_v2::StagedM3File,
    pub mtime: i64,
}

/// Deduplicates paths and stages every commit file into CAS (auto-selecting M3 Zstd-frame /
/// FastCDC / whole-blob layout + verifying byte-exact BLAKE3) completely WITHOUT SQLite locks.
pub fn stage_commit_v2_files(
    cas: &CasStore,
    files: Vec<SnapshotFileInput>,
    known_archived_hashes: &HashSet<String>,
) -> VaultResult<Vec<StagedCommitV2File>> {
    let mut normalized_inputs: BTreeMap<String, SnapshotFileInput> = BTreeMap::new();
    for item in files {
        let norm_rel = normalize_rel_path(&item.rel_path)?;
        normalized_inputs.insert(
            norm_rel.clone(),
            SnapshotFileInput {
                rel_path: norm_rel,
                abs_source_path: item.abs_source_path,
                role: item.role,
            },
        );
    }

    let mut staged_files = Vec::with_capacity(normalized_inputs.len());
    for item in normalized_inputs.into_values() {
        let src_path = Path::new(&item.abs_source_path);
        if !src_path.is_file() {
            return Err(VaultError::NotFound(format!(
                "Snapshot source file not found: {}",
                item.abs_source_path
            )));
        }
        let mtime = fs::metadata(src_path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let staged =
            crate::storage_v2::stage_file_default_chunked(cas, src_path, known_archived_hashes)?;
        staged_files.push(StagedCommitV2File {
            item,
            staged,
            mtime,
        });
    }
    Ok(staged_files)
}

/// Commits pre-staged M3 CAS files into SQLite with optimistic concurrency (`expected_head_id`)
/// and idempotency (`idempotency_key`), holding the DB write lock ONLY for fast SQLite operations.
pub fn commit_staged_v2(
    db: &VaultDb,
    cas: &CasStore,
    input: CreateCommitV2Input,
    staged_files: Vec<StagedCommitV2File>,
) -> VaultResult<CreateCommitV2Result> {
    let (asset_id, variant_id) = resolve_asset_and_variant(db, &input.asset_id)?;
    let branch_name = validate_ref_name(if input.branch_name.trim().is_empty() {
        DEFAULT_BRANCH
    } else {
        &input.branch_name
    })?;

    let version_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let variant = db.get_variant(&variant_id)?;

    // Atomic SQLite transaction: re-check idempotency, verify expectedHeadId, persist layouts/commit, advance ref!
    let conn = db.connection();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let tx_res: VaultResult<(String, RefRecord, bool)> = (|| {
        if let Some(ref key) = input.idempotency_key {
            let clean_key = key.trim();
            if !clean_key.is_empty() {
                if let Some(existing_vid) = db.get_idempotent_commit(clean_key, &asset_id)? {
                    let branch_ref = db
                        .get_ref(&asset_id, RefKind::Branch, &branch_name)?
                        .ok_or_else(|| {
                            VaultError::NotFound(format!("Branch '{branch_name}' not found"))
                        })?;
                    return Ok((existing_vid, branch_ref, true));
                }
            }
        }

        let current_ref = db.get_ref(&asset_id, RefKind::Branch, &branch_name)?;
        let actual_head_id = current_ref.as_ref().map(|r| r.target_version_id.clone());

        if let Some(ref exp_raw) = input.expected_head_id {
            let exp_norm = if exp_raw.trim().is_empty() {
                None
            } else {
                Some(exp_raw.trim().to_string())
            };
            if exp_norm != actual_head_id {
                return Err(VaultError::HeadMoved {
                    expected_head_id: exp_norm,
                    actual_head_id,
                });
            }
        }

        let version_label = match input
            .version_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(lbl) => lbl.to_string(),
            None => suggest_next_label(db, &variant_id, &branch_name)?,
        };

        let mut total_raw_size: u64 = 0;
        let mut total_stored_size: u64 = 0;
        let mut vf_list: Vec<VersionFile> = Vec::with_capacity(staged_files.len());

        for sf in staged_files {
            let (file_hash, raw_size, inc_stored) =
                crate::storage_v2::commit_staged_m3_file(db, &sf.staged)?;
            total_raw_size += raw_size;
            total_stored_size += inc_stored;

            let vf = VersionFile {
                id: Uuid::new_v4().to_string(),
                version_id: version_id.clone(),
                rel_path: sf.item.rel_path,
                abs_source_path: sf.item.abs_source_path,
                role: sf.item.role,
                blake3_hash: file_hash,
                raw_size,
                stored_size: inc_stored,
                mtime: sf.mtime,
            };
            vf_list.push(vf);
        }

        let version = Version {
            id: version_id.clone(),
            variant_id: variant_id.clone(),
            parent_version_id: actual_head_id.clone(),
            branch_name: branch_name.clone(),
            version_label,
            message: input.message,
            is_release: input.is_release,
            source_type: input.source_type,
            source_ref: input.source_ref,
            thumbnail_path: input.thumbnail_path.clone().or(variant.thumbnail_path.clone()),
            total_raw_size,
            total_stored_size,
            file_count: vf_list.len() as u64,
            pmx_stats: input.pmx_stats.clone(),
            created_at: now,
            sync_state: crate::models::CommitSyncState::Complete,
            origin_node_id: String::new(),
            origin_node_name: String::new(),
            uploaded_files: vf_list.len() as u64,
            total_files: vf_list.len() as u64,
            uploaded_bytes: total_raw_size,
            total_bytes: total_raw_size,
            sync_updated_at: String::new(),
        };

        db.insert_version(&version)?;
        if let Some(ref pid) = actual_head_id {
            db.insert_commit_parents(&version.id, std::slice::from_ref(pid))?;
        }

        for vf in vf_list {
            conn.execute(
                "UPDATE blobs SET ref_count = ref_count + 1 WHERE blake3_hash = ?1",
                rusqlite::params![vf.blake3_hash],
            )?;
            db.insert_version_file(&vf)?;
        }

        let branch_ref = db.advance_branch_ref(&asset_id, &branch_name, &version.id, "commit")?;

        if let Some(ref key) = input.idempotency_key {
            let clean_key = key.trim();
            if !clean_key.is_empty() {
                db.record_idempotent_commit(clean_key, &asset_id, &version.id)?;
            }
        }

        // Only update legacy active_version_id when committing to main (or if no active version existed yet)
        if branch_name == DEFAULT_BRANCH || variant.active_version_id.is_none() {
            db.update_variant_active_version(
                &variant_id,
                Some(&version.id),
                input.pmx_stats.as_ref(),
                input.thumbnail_path.as_deref(),
            )?;
        }

        Ok((version.id, branch_ref, false))
    })();

    match tx_res {
        Ok((vid, branch_ref, replay)) => {
            conn.execute_batch("COMMIT")?;
            let commit = build_commit_graph_node(db, cas, &asset_id, &vid)?;
            Ok(CreateCommitV2Result {
                commit,
                branch_ref,
                idempotent_replay: replay,
                propagation_summary: None,
            })
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

/// Creates a commit on `branch_name` with optimistic concurrency (`expected_head_id` -> 409 `HEAD_MOVED`)
/// and idempotency (`idempotency_key`). All file hashing/compression occurs OUTSIDE the SQLite transaction.
pub fn create_commit_v2(
    db: &VaultDb,
    cas: &CasStore,
    mut input: CreateCommitV2Input,
) -> VaultResult<CreateCommitV2Result> {
    let (asset_id, _variant_id) = resolve_asset_and_variant(db, &input.asset_id)?;
    let branch_name = validate_ref_name(if input.branch_name.trim().is_empty() {
        DEFAULT_BRANCH
    } else {
        &input.branch_name
    })?;

    // 1. Idempotency replay check (fast path before hashing files)
    if let Some(ref key) = input.idempotency_key {
        let clean_key = key.trim();
        if !clean_key.is_empty() {
            if let Some(existing_vid) = db.get_idempotent_commit(clean_key, &asset_id)? {
                let commit = build_commit_graph_node(db, cas, &asset_id, &existing_vid)?;
                let branch_ref = db
                    .get_ref(&asset_id, RefKind::Branch, &branch_name)?
                    .ok_or_else(|| {
                        VaultError::NotFound(format!("Branch '{branch_name}' not found"))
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

    // 2. Stage files into CAS (auto-selecting M3 Zstd-frame / FastCDC / whole-blob layout) OUTSIDE SQLite lock!
    let files = std::mem::take(&mut input.files);
    let empty_known = HashSet::new();
    let staged_files = stage_commit_v2_files(cas, files, &empty_known)?;
    commit_staged_v2(db, cas, input, staged_files)
}

/// Resolves a branch name, tag name, or raw commit ID to a verified commit ID on `asset_id`.
pub fn resolve_ref_or_commit(
    db: &VaultDb,
    asset_id: &str,
    variant_id: &str,
    ref_or_commit: &str,
) -> VaultResult<String> {
    let token = ref_or_commit.trim();
    if token.is_empty() {
        return Err(VaultError::InvalidArgument(
            "sourceRefOrCommit cannot be empty".to_string(),
        ));
    }
    if let Some(r) = db.get_ref(asset_id, RefKind::Branch, token)? {
        return Ok(r.target_version_id);
    }
    if let Some(r) = db.get_ref(asset_id, RefKind::Tag, token)? {
        return Ok(r.target_version_id);
    }
    let v = db.get_version(token)?;
    if v.variant_id != variant_id {
        return Err(VaultError::InvalidArgument(format!(
            "Commit {token} does not belong to asset {asset_id}"
        )));
    }
    Ok(v.id)
}

/// Finds the Lowest Common Ancestor (LCA) of two commits in the `commit_parents` DAG via BFS.
pub fn find_lca(db: &VaultDb, commit_a: &str, commit_b: &str) -> VaultResult<Option<String>> {
    if commit_a == commit_b {
        return Ok(Some(commit_a.to_string()));
    }

    // BFS from A recording distance to every ancestor
    let mut anc_a: HashMap<String, usize> = HashMap::new();
    let mut queue_a: VecDeque<(String, usize)> = VecDeque::new();
    anc_a.insert(commit_a.to_string(), 0);
    queue_a.push_back((commit_a.to_string(), 0));

    while let Some((node, dist)) = queue_a.pop_front() {
        for p in db.list_commit_parents(&node)? {
            if !anc_a.contains_key(&p) {
                anc_a.insert(p.clone(), dist + 1);
                queue_a.push_back((p, dist + 1));
            }
        }
    }

    // BFS from B; pick common ancestor minimizing combined distance
    let mut visited_b: HashSet<String> = HashSet::new();
    let mut queue_b: VecDeque<(String, usize)> = VecDeque::new();
    visited_b.insert(commit_b.to_string());
    queue_b.push_back((commit_b.to_string(), 0));

    let mut best: Option<(String, usize)> = None;
    while let Some((node, dist_b)) = queue_b.pop_front() {
        if let Some(&dist_a) = anc_a.get(&node) {
            let total = dist_a + dist_b;
            best = match best {
                Some((_, best_d)) if best_d <= total => best,
                _ => Some((node.clone(), total)),
            };
        }
        for p in db.list_commit_parents(&node)? {
            if visited_b.insert(p.clone()) {
                queue_b.push_back((p, dist_b + 1));
            }
        }
    }

    Ok(best.map(|(id, _)| id))
}

struct ComputedMerge {
    asset_id: String,
    variant_id: String,
    base_commit_id: Option<String>,
    source_commit_id: String,
    target_commit_id: String,
    auto_merged_files: Vec<MergeAutoFileItem>,
    conflicts: Vec<MergeConflictItem>,
    unchanged_count: u64,
    ours_map: BTreeMap<String, VersionFile>,
    theirs_map: BTreeMap<String, VersionFile>,
    base_map: BTreeMap<String, VersionFile>,
}

fn compute_three_way_merge(
    db: &VaultDb,
    asset_id_or_variant: &str,
    source_ref_or_commit: &str,
    target_branch: &str,
) -> VaultResult<ComputedMerge> {
    let (asset_id, variant_id) = resolve_asset_and_variant(db, asset_id_or_variant)?;
    let source_commit_id =
        resolve_ref_or_commit(db, &asset_id, &variant_id, source_ref_or_commit)?;
    let target_ref = db
        .get_ref(&asset_id, RefKind::Branch, target_branch.trim())?
        .ok_or_else(|| {
            VaultError::NotFound(format!("Target branch '{target_branch}' not found"))
        })?;
    let target_commit_id = target_ref.target_version_id;

    let base_commit_id = find_lca(db, &target_commit_id, &source_commit_id)?;

    let base_map: BTreeMap<String, VersionFile> = match base_commit_id {
        Some(ref bid) => db
            .list_version_files(bid)?
            .into_iter()
            .map(|f| (f.rel_path.clone(), f))
            .collect(),
        None => BTreeMap::new(),
    };
    let ours_map: BTreeMap<String, VersionFile> = db
        .list_version_files(&target_commit_id)?
        .into_iter()
        .map(|f| (f.rel_path.clone(), f))
        .collect();
    let theirs_map: BTreeMap<String, VersionFile> = db
        .list_version_files(&source_commit_id)?
        .into_iter()
        .map(|f| (f.rel_path.clone(), f))
        .collect();

    let mut all_paths: HashSet<String> = HashSet::new();
    for k in base_map.keys() {
        all_paths.insert(k.clone());
    }
    for k in ours_map.keys() {
        all_paths.insert(k.clone());
    }
    for k in theirs_map.keys() {
        all_paths.insert(k.clone());
    }
    let mut sorted_paths: Vec<String> = all_paths.into_iter().collect();
    sorted_paths.sort();

    let mut auto_merged_files = Vec::new();
    let mut conflicts = Vec::new();
    let mut unchanged_count: u64 = 0;

    for rel in sorted_paths {
        let b = base_map.get(&rel);
        let o = ours_map.get(&rel);
        let t = theirs_map.get(&rel);

        let bh = b.map(|f| f.blake3_hash.as_str());
        let oh = o.map(|f| f.blake3_hash.as_str());
        let th = t.map(|f| f.blake3_hash.as_str());

        if oh == th {
            // Identical on both sides (or both deleted)
            if o.is_some() {
                unchanged_count += 1;
            }
            continue;
        }

        if oh == bh {
            // Ours did not change relative to base -> cleanly take theirs!
            match t {
                Some(tf) => auto_merged_files.push(MergeAutoFileItem {
                    rel_path: rel,
                    role: tf.role,
                    action: if b.is_none() {
                        "added".to_string()
                    } else {
                        "modified".to_string()
                    },
                    source: "theirs".to_string(),
                    blake3_hash: Some(tf.blake3_hash.clone()),
                    raw_size: Some(tf.raw_size),
                }),
                None => {
                    let role = b.map(|f| f.role).unwrap_or(FileRole::Other);
                    auto_merged_files.push(MergeAutoFileItem {
                        rel_path: rel,
                        role,
                        action: "deleted".to_string(),
                        source: "theirs".to_string(),
                        blake3_hash: None,
                        raw_size: None,
                    });
                }
            }
        } else if th == bh {
            // Theirs did not change relative to base -> cleanly keep ours!
            match o {
                Some(of) => auto_merged_files.push(MergeAutoFileItem {
                    rel_path: rel,
                    role: of.role,
                    action: "kept_ours".to_string(),
                    source: "ours".to_string(),
                    blake3_hash: Some(of.blake3_hash.clone()),
                    raw_size: Some(of.raw_size),
                }),
                None => {
                    let role = b.map(|f| f.role).unwrap_or(FileRole::Other);
                    auto_merged_files.push(MergeAutoFileItem {
                        rel_path: rel,
                        role,
                        action: "deleted".to_string(),
                        source: "ours".to_string(),
                        blake3_hash: None,
                        raw_size: None,
                    });
                }
            }
        } else {
            // Genuine 3-way conflict (NEVER resolve by mtime!)
            let (kind, reason) = match (b, o, t) {
                (None, Some(_), Some(_)) => ("both_added", "双侧均新增了同名文件且内容不同"),
                (Some(_), Some(_), Some(_)) => ("both_modified", "双侧相对共同祖先均修改了该文件"),
                (Some(_), Some(_), None) => ("modify_delete", "目标分支修改了该文件，而源分支删除了它"),
                (Some(_), None, Some(_)) => ("delete_modify", "目标分支删除了该文件，而源分支修改了它"),
                _ => ("both_modified", "双侧相对共同祖先存在内容冲突"),
            };
            let role = o
                .or(t)
                .or(b)
                .map(|f| f.role)
                .unwrap_or(FileRole::Other);
            conflicts.push(MergeConflictItem {
                rel_path: rel,
                role,
                kind: kind.to_string(),
                reason: reason.to_string(),
                base_hash: bh.map(ToOwned::to_owned),
                ours_hash: oh.map(ToOwned::to_owned),
                theirs_hash: th.map(ToOwned::to_owned),
                ours_size: o.map(|f| f.raw_size),
                theirs_size: t.map(|f| f.raw_size),
            });
        }
    }

    Ok(ComputedMerge {
        asset_id,
        variant_id,
        base_commit_id,
        source_commit_id,
        target_commit_id,
        auto_merged_files,
        conflicts,
        unchanged_count,
        ours_map,
        theirs_map,
        base_map,
    })
}

/// Previews a 3-way merge using LCA without mutating any refs or creating commits.
pub fn preview_merge(
    db: &VaultDb,
    asset_id_or_variant: &str,
    source_ref_or_commit: &str,
    target_branch: &str,
) -> VaultResult<MergePreviewResponse> {
    let m = compute_three_way_merge(db, asset_id_or_variant, source_ref_or_commit, target_branch)?;
    let source_ver = db.get_version(&m.source_commit_id)?;
    let target_ver = db.get_version(&m.target_commit_id)?;
    let mut warnings = Vec::new();
    if m.base_commit_id.is_none() {
        warnings.push("两个分支无共同祖先提交，将按无基线三方对比处理所有同名文件冲突。".to_string());
    }
    Ok(MergePreviewResponse {
        asset_id: m.asset_id,
        base_commit_id: m.base_commit_id,
        source_ref_or_commit: source_ref_or_commit.to_string(),
        source_commit_id: m.source_commit_id,
        source_label: source_ver.version_label,
        target_branch: target_branch.to_string(),
        target_commit_id: m.target_commit_id.clone(),
        target_head_id: m.target_commit_id,
        target_label: target_ver.version_label,
        can_auto_merge: m.conflicts.is_empty(),
        auto_merged_files: m.auto_merged_files,
        conflicts: m.conflicts,
        unchanged_count: m.unchanged_count,
        warnings,
    })
}

/// Executes a 3-way merge creating a genuine 2-parent merge commit in `commit_parents`.
/// Requires explicit `"ours"|"theirs"` resolutions for every conflict and validates `expected_target_head_id`.
pub fn commit_merge(
    db: &VaultDb,
    cas: &CasStore,
    input: MergeCommitInput,
) -> VaultResult<MergeCommitResult> {
    let m = compute_three_way_merge(
        db,
        &input.asset_id,
        &input.source_ref_or_commit,
        &input.target_branch,
    )?;

    // Validate every conflict has an explicit valid resolution
    let mut unresolved = Vec::new();
    for c in &m.conflicts {
        match input.resolutions.get(&c.rel_path).map(|s| s.to_ascii_lowercase()) {
            Some(ref choice) if choice == "ours" || choice == "theirs" => {}
            _ => unresolved.push(format!("{} ({})", c.rel_path, c.kind)),
        }
    }
    if !unresolved.is_empty() {
        return Err(VaultError::MergeConflict {
            count: unresolved.len(),
            details: unresolved,
        });
    }

    // Build final merged file list from base/ours/theirs + explicit conflict resolutions
    let mut all_paths: HashSet<String> = HashSet::new();
    for k in m.base_map.keys() {
        all_paths.insert(k.clone());
    }
    for k in m.ours_map.keys() {
        all_paths.insert(k.clone());
    }
    for k in m.theirs_map.keys() {
        all_paths.insert(k.clone());
    }
    let mut sorted_paths: Vec<String> = all_paths.into_iter().collect();
    sorted_paths.sort();

    let conflict_set: HashSet<&str> = m.conflicts.iter().map(|c| c.rel_path.as_str()).collect();
    let mut merged_files: Vec<VersionFile> = Vec::new();

    for rel in sorted_paths {
        let b = m.base_map.get(&rel);
        let o = m.ours_map.get(&rel);
        let t = m.theirs_map.get(&rel);

        let chosen: Option<&VersionFile> = if conflict_set.contains(rel.as_str()) {
            match input.resolutions.get(&rel).map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("theirs") => t,
                _ => o,
            }
        } else {
            let bh = b.map(|f| f.blake3_hash.as_str());
            let oh = o.map(|f| f.blake3_hash.as_str());
            let th = t.map(|f| f.blake3_hash.as_str());
            if oh == th || th == bh {
                o
            } else {
                t
            }
        };

        if let Some(f) = chosen {
            merged_files.push(f.clone());
        }
    }

    let version_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let target_branch = input.target_branch.trim().to_string();
    let variant = db.get_variant(&m.variant_id)?;
    let source_ver = db.get_version(&m.source_commit_id)?;
    let target_ver = db.get_version(&m.target_commit_id)?;

    let conn = db.connection();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let tx_res: VaultResult<(RefRecord, u64)> = (|| {
        // Re-check target head concurrency inside transaction
        let cur_target = db
            .get_ref(&m.asset_id, RefKind::Branch, &target_branch)?
            .ok_or_else(|| {
                VaultError::NotFound(format!("Target branch '{target_branch}' not found"))
            })?;
        let actual_head = Some(cur_target.target_version_id.clone());
        if let Some(ref exp_raw) = input.expected_target_head_id {
            let exp_norm = if exp_raw.trim().is_empty() {
                None
            } else {
                Some(exp_raw.trim().to_string())
            };
            if exp_norm != actual_head {
                return Err(VaultError::HeadMoved {
                    expected_head_id: exp_norm,
                    actual_head_id: actual_head,
                });
            }
        }
        if cur_target.target_version_id != m.target_commit_id {
            return Err(VaultError::HeadMoved {
                expected_head_id: Some(m.target_commit_id.clone()),
                actual_head_id: actual_head,
            });
        }

        let version_label = match input
            .version_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(lbl) => lbl.to_string(),
            None => suggest_next_label(db, &m.variant_id, &target_branch)?,
        };

        let message = input
            .message
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "合并 '{}' ({}) 到 '{}' ({})",
                    input.source_ref_or_commit,
                    source_ver.version_label,
                    target_branch,
                    target_ver.version_label
                )
            });

        let total_raw_size: u64 = merged_files.iter().map(|f| f.raw_size).sum();
        let file_count = merged_files.len() as u64;

        let version = Version {
            id: version_id.clone(),
            variant_id: m.variant_id.clone(),
            parent_version_id: Some(m.target_commit_id.clone()),
            branch_name: target_branch.clone(),
            version_label,
            message,
            is_release: input.is_release,
            source_type: SourceType::Snapshot,
            source_ref: Some(format!(
                "merge:{}+{}",
                m.target_commit_id, m.source_commit_id
            )),
            thumbnail_path: target_ver
                .thumbnail_path
                .clone()
                .or(source_ver.thumbnail_path.clone())
                .or(variant.thumbnail_path.clone()),
            total_raw_size,
            total_stored_size: 0, // Reuses 100% existing CAS blobs!
            file_count,
            pmx_stats: source_ver.pmx_stats.clone().or(target_ver.pmx_stats.clone()),
            created_at: now,
            sync_state: crate::models::CommitSyncState::Complete,
            origin_node_id: String::new(),
            origin_node_name: String::new(),
            uploaded_files: file_count,
            total_files: file_count,
            uploaded_bytes: total_raw_size,
            total_bytes: total_raw_size,
            sync_updated_at: String::new(),
        };

        db.insert_version(&version)?;
        // Record BOTH parents in exact order: ordinal 0 = target (ours), ordinal 1 = source (theirs)
        let parents = if m.target_commit_id == m.source_commit_id {
            vec![m.target_commit_id.clone()]
        } else {
            vec![m.target_commit_id.clone(), m.source_commit_id.clone()]
        };
        db.insert_commit_parents(&version.id, &parents)?;

        for f in &merged_files {
            let blob = db.get_blob(&f.blake3_hash)?.ok_or_else(|| {
                VaultError::InvalidArgument(format!("Missing blob {} during merge", f.blake3_hash))
            })?;
            db.record_blob_ref(
                &blob.blake3_hash,
                blob.raw_size,
                blob.stored_size,
                blob.compression,
            )?;
            let new_vf = VersionFile {
                id: Uuid::new_v4().to_string(),
                version_id: version.id.clone(),
                rel_path: f.rel_path.clone(),
                abs_source_path: f.abs_source_path.clone(),
                role: f.role,
                blake3_hash: f.blake3_hash.clone(),
                raw_size: f.raw_size,
                stored_size: 0,
                mtime: f.mtime,
            };
            db.insert_version_file(&new_vf)?;
        }

        let branch_ref = db.advance_branch_ref(&m.asset_id, &target_branch, &version.id, "merge")?;

        if target_branch == DEFAULT_BRANCH {
            db.update_variant_active_version(
                &m.variant_id,
                Some(&version.id),
                version.pmx_stats.as_ref(),
                None,
            )?;
        }

        Ok((branch_ref, file_count))
    })();

    match tx_res {
        Ok((branch_ref, merged_file_count)) => {
            conn.execute_batch("COMMIT")?;
            let commit = build_commit_graph_node(db, cas, &m.asset_id, &version_id)?;
            let conflict_count = m.conflicts.len() as u64;
            Ok(MergeCommitResult {
                version_id: commit.id.clone(),
                version_label: commit.version_label.clone(),
                parents: commit.parents.clone(),
                target_branch: target_branch.clone(),
                conflict_count,
                commit,
                branch_ref,
                base_commit_id: m.base_commit_id,
                merged_file_count,
                resolved_conflicts: conflict_count,
            })
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

/// Produces a deterministic, sorted manifest (`schemaVersion: 1`) for a commit, checking
/// CAS availability for every file completely independent of workspace disk presence.
pub fn get_commit_manifest(
    db: &VaultDb,
    cas: &CasStore,
    commit_id: &str,
) -> VaultResult<CommitManifestResponse> {
    let version = db.get_version(commit_id)?;
    let (asset_id, _) = db.resolve_asset_ids(&version.variant_id)?;
    let mut files = db.list_version_files(commit_id)?;
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let mut entries = Vec::new();
    let mut all_available = version.sync_state.is_complete();
    let mut hash_buf = String::new();

    if files.is_empty() && !version.sync_state.is_complete() {
        let mut pending = db.list_pending_commit_files(commit_id)?;
        pending.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        let primary_pmx_path = pending
            .iter()
            .filter(|f| f.file_role == FileRole::Pmx)
            .max_by_key(|f| {
                let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
                (if is_lite { 0 } else { 1 }, f.raw_size)
            })
            .map(|f| f.rel_path.clone());

        let primary_blend_path = pending
            .iter()
            .filter(|f| f.file_role == FileRole::Blend)
            .max_by_key(|f| f.raw_size)
            .map(|f| f.rel_path.clone());

        entries.reserve(pending.len());
        for pf in &pending {
            let avail = match pf.layout {
                crate::models::LayoutKind::WholeBlob => cas
                    .locate_existing_blob(&pf.blake3_hash)
                    .ok()
                    .flatten()
                    .is_some(),
                crate::models::LayoutKind::Chunked => {
                    !pf.chunks.is_empty()
                        && pf.chunks.iter().all(|c| {
                            cas.locate_existing_chunk(&c.chunk_hash)
                                .ok()
                                .flatten()
                                .is_some()
                        })
                }
            };
            let is_primary = primary_pmx_path.as_deref() == Some(pf.rel_path.as_str())
                || primary_blend_path.as_deref() == Some(pf.rel_path.as_str());

            hash_buf.push_str(&pf.rel_path);
            hash_buf.push('|');
            hash_buf.push_str(pf.file_role.as_str());
            hash_buf.push('|');
            hash_buf.push_str(&pf.blake3_hash);
            hash_buf.push('|');
            hash_buf.push_str(&pf.raw_size.to_string());
            hash_buf.push('\n');

            entries.push(ManifestFileEntry {
                file_id: format!("pending:{}", pf.rel_path),
                rel_path: pf.rel_path.clone(),
                role: pf.file_role,
                blake3_hash: pf.blake3_hash.clone(),
                raw_size: pf.raw_size,
                is_primary,
                available_in_vault: avail,
            });
        }
    } else {
        // Determine primary PMX & primary Blend (largest non-Lite)
        let primary_pmx_id = files
            .iter()
            .filter(|f| f.role == FileRole::Pmx)
            .max_by_key(|f| {
                let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
                (if is_lite { 0 } else { 1 }, f.raw_size)
            })
            .map(|f| f.id.clone());

        let primary_blend_id = files
            .iter()
            .filter(|f| f.role == FileRole::Blend)
            .max_by_key(|f| f.raw_size)
            .map(|f| f.id.clone());

        entries.reserve(files.len());
        for f in &files {
            let avail = is_archived_file_available(db, cas, &f.blake3_hash);
            if !avail {
                all_available = false;
            }
            let is_primary = primary_pmx_id.as_deref() == Some(&f.id)
                || primary_blend_id.as_deref() == Some(&f.id);

            hash_buf.push_str(&f.rel_path);
            hash_buf.push('|');
            hash_buf.push_str(f.role.as_str());
            hash_buf.push('|');
            hash_buf.push_str(&f.blake3_hash);
            hash_buf.push('|');
            hash_buf.push_str(&f.raw_size.to_string());
            hash_buf.push('\n');

            entries.push(ManifestFileEntry {
                file_id: f.id.clone(),
                rel_path: f.rel_path.clone(),
                role: f.role,
                blake3_hash: f.blake3_hash.clone(),
                raw_size: f.raw_size,
                is_primary,
                available_in_vault: avail,
            });
        }
    }

    let manifest_hash = CasStore::hash_bytes(hash_buf.as_bytes());
    let total_raw_size: u64 = entries.iter().map(|e| e.raw_size).sum();

    Ok(CommitManifestResponse {
        schema_version: 1,
        asset_id,
        commit_id: version.id,
        version_label: version.version_label,
        branch_name: version.branch_name,
        message: version.message,
        is_release: version.is_release,
        created_at: version.created_at,
        manifest_hash,
        total_raw_size,
        file_count: entries.len() as u64,
        all_available_in_vault: all_available,
        files: entries,
    })
}

/// Entry for synthesizing an immutable commit from either raw bytes (stored via M3 CAS)
/// OR an already-archived CAS `file_hash` (0 extra bytes stored — ideal for L2 parts, M5 shared WAVs, and M7/M8/M9 assemblies!).
#[derive(Debug, Clone)]
pub enum CommitEntrySource {
    ExistingHash {
        blake3_hash: String,
        raw_size: u64,
    },
    RawBytes {
        bytes: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
pub struct SynthesizedCommitEntry {
    pub rel_path: String,
    pub role: FileRole,
    pub source: CommitEntrySource,
}

/// Creates an immutable commit on `asset_id_or_variant` directly from synthesized entries
/// (combining zero-copy reused CAS hashes and newly generated bytes like extracted PMX, manifests, or assembled models).
#[allow(clippy::too_many_arguments)]
pub fn create_commit_from_entries(
    db: &VaultDb,
    cas: &CasStore,
    asset_id_or_variant: &str,
    branch_name: &str,
    parent_commit_ids: &[String],
    version_label: Option<&str>,
    message: &str,
    is_release: bool,
    source_ref: Option<&str>,
    entries: Vec<SynthesizedCommitEntry>,
) -> VaultResult<CreateCommitV2Result> {
    let (asset_id, variant_id) = resolve_asset_and_variant(db, asset_id_or_variant)?;
    let branch_name = validate_ref_name(branch_name)?;
    let variant = db.get_variant(&variant_id)?;

    // Stage all RawBytes entries into CAS outside SQLite write lock!
    let mut resolved_files: Vec<(String, FileRole, String, u64, u64)> =
        Vec::with_capacity(entries.len());
    let mut dedup_paths: BTreeMap<String, usize> = BTreeMap::new();

    for entry in entries {
        let norm_rel = normalize_rel_path(&entry.rel_path)?;
        let (hash, raw_size, inc_stored) = match entry.source {
            CommitEntrySource::ExistingHash {
                blake3_hash,
                raw_size,
            } => {
                let h = blake3_hash.trim().to_ascii_lowercase();
                if !is_archived_file_available(db, cas, &h) {
                    return Err(VaultError::MissingDependency {
                        missing: vec![format!("{} ({h})", norm_rel)],
                    });
                }
                (h, raw_size, 0)
            }
            CommitEntrySource::RawBytes { bytes } => {
                let h = CasStore::hash_bytes(&bytes);
                let sz = bytes.len() as u64;
                if is_archived_file_available(db, cas, &h) {
                    (h, sz, 0)
                } else {
                    let stored = cas.put_bytes(&bytes, Some(&norm_rel))?;
                    let existed = db.ensure_blob_present(
                        &stored.blake3_hash,
                        stored.raw_size,
                        stored.stored_size,
                        stored.compression,
                    )?;
                    let inc = if existed { 0 } else { stored.stored_size };
                    (stored.blake3_hash, stored.raw_size, inc)
                }
            }
        };

        if let Some(&idx) = dedup_paths.get(&norm_rel) {
            resolved_files[idx] = (norm_rel, entry.role, hash, raw_size, inc_stored);
        } else {
            dedup_paths.insert(norm_rel.clone(), resolved_files.len());
            resolved_files.push((norm_rel, entry.role, hash, raw_size, inc_stored));
        }
    }

    let version_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();

    let conn = db.connection();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let tx_res: VaultResult<RefRecord> = (|| {
        let cur_head = db
            .get_ref(&asset_id, RefKind::Branch, &branch_name)?
            .map(|r| r.target_version_id);

        let effective_parents: Vec<String> = if !parent_commit_ids.is_empty() {
            parent_commit_ids.to_vec()
        } else if let Some(ref h) = cur_head {
            vec![h.clone()]
        } else {
            Vec::new()
        };

        let label = match version_label.map(str::trim).filter(|s| !s.is_empty()) {
            Some(l) => l.to_string(),
            None => suggest_next_label(db, &variant_id, &branch_name)?,
        };

        let total_raw_size: u64 = resolved_files.iter().map(|f| f.3).sum();
        let total_stored_size: u64 = resolved_files.iter().map(|f| f.4).sum();

        let version = Version {
            id: version_id.clone(),
            variant_id: variant_id.clone(),
            parent_version_id: effective_parents.first().cloned(),
            branch_name: branch_name.clone(),
            version_label: label,
            message: message.to_string(),
            is_release,
            source_type: SourceType::Snapshot,
            source_ref: source_ref.map(ToOwned::to_owned),
            thumbnail_path: variant.thumbnail_path.clone(),
            total_raw_size,
            total_stored_size,
            file_count: resolved_files.len() as u64,
            pmx_stats: None,
            created_at: now,
            sync_state: crate::models::CommitSyncState::Complete,
            origin_node_id: String::new(),
            origin_node_name: String::new(),
            uploaded_files: resolved_files.len() as u64,
            total_files: resolved_files.len() as u64,
            uploaded_bytes: total_raw_size,
            total_bytes: total_raw_size,
            sync_updated_at: String::new(),
        };

        db.insert_version(&version)?;
        if !effective_parents.is_empty() {
            db.insert_commit_parents(&version.id, &effective_parents)?;
        }

        for (rel_path, role, hash, raw_size, inc_stored) in resolved_files {
            db.increment_blob_ref_count(&hash)?;
            let vf = VersionFile {
                id: Uuid::new_v4().to_string(),
                version_id: version.id.clone(),
                rel_path,
                abs_source_path: String::new(),
                role,
                blake3_hash: hash,
                raw_size,
                stored_size: inc_stored,
                mtime: 0,
            };
            db.insert_version_file(&vf)?;
        }

        let branch_ref =
            db.advance_branch_ref(&asset_id, &branch_name, &version.id, "synthesized_commit")?;
        if branch_name == DEFAULT_BRANCH || variant.active_version_id.is_none() {
            db.update_variant_active_version(&variant_id, Some(&version.id), None, None)?;
        }
        Ok(branch_ref)
    })();

    match tx_res {
        Ok(branch_ref) => {
            conn.execute_batch("COMMIT")?;
            let commit = build_commit_graph_node(db, cas, &asset_id, &version_id)?;
            Ok(CreateCommitV2Result {
                commit,
                branch_ref,
                idempotent_replay: false,
                propagation_summary: None,
            })
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}
