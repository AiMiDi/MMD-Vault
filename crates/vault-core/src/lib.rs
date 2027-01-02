pub mod archive_reader;
pub mod auth;
pub mod cas;
pub mod db;
pub mod error;
pub mod mirror_core;
pub mod models;
pub mod projects_hub;
pub mod skills_hub;
pub mod storage_v2;
pub mod tools_hub;
pub mod v2_engine;
pub mod versioning;
pub mod workspace;

use std::path::{Path, PathBuf};

pub use archive_reader::{
    is_archived_file_available, open_archived_file, ArchivedFileHandle, ArchivedRangeReader,
    ArchivedStreamReader, ResolvedChunkSlice, VerifyScratch,
};
pub use auth::{
    constant_time_eq, AuthAdminRecord, AuthApiTokenRecord, AuthSessionRecord,
    AUTH_ADMIN_CONFIG_KEY, AUTH_API_TOKEN_KEY, AUTH_SESSIONS_KEY,
};
pub use cas::{CasStore, StoredBlobInfo, StoredChunkInfo};
pub use db::{resolve_sqlite_journal_mode, VaultDb};
pub use error::{VaultError, VaultResult};
pub use mirror_core::*;
pub use models::*;
pub use projects_hub::*;
pub use skills_hub::*;
pub use tools_hub::*;
pub use storage_v2::{
    commit_staged_m3_file, compute_storage_stats_db_part, delete_history_versions,
    delete_history_versions_with_pins, finalize_storage_stats_disk_usage,
    stage_file_default_chunked, stage_file_with_chunking, sweep_unreferenced_storage,
    sweep_unreferenced_storage_with_options, StagedM3File, ORPHAN_DISK_GRACE,
};
pub use v2_engine::{
    build_branch_composition_summary, build_dependent_branch_summary,
    get_branch_composition_summary, list_branch_compositions_with_drift,
    list_dependent_branches_with_drift, stage_commit_v2_files, CommitEntrySource,
    StagedCommitV2File, SynthesizedCommitEntry,
};
pub use versioning::{
    collect_directory_files, execute_commit_verify, execute_verify_targets, normalize_rel_path,
    snapshot_commit_verify_targets, snapshot_verify_targets, stage_version_files, verify_commit,
    CommitVerifySnapshot, StagedVersionFile, VerifyTarget, DEFAULT_BRANCH, SAFETY_BACKUP_BRANCH,
};
pub use workspace::{
    BindOrFetchInput, CreateShelfInput, PlanWorkspaceActionInput, RemoteVerificationContext,
};

/// High-level entry point uniting SQLite metadata storage, BLAKE3+Zstd CAS, and version control.
pub struct VaultEngine {
    db: VaultDb,
    cas: CasStore,
}

impl VaultEngine {
    /// Opens or initializes a vault rooted at `vault_root` (supports local drives and NAS UNC paths).
    pub fn open(vault_root: impl Into<PathBuf>) -> VaultResult<Self> {
        let cas = CasStore::new(vault_root)?;
        let db = VaultDb::open(&cas.db_path())?;
        Ok(Self { db, cas })
    }

    pub fn vault_root(&self) -> &Path {
        self.cas.vault_root()
    }

    pub fn db(&self) -> &VaultDb {
        &self.db
    }

    pub fn cas(&self) -> &CasStore {
        &self.cas
    }

    pub fn get_library_tree(&self) -> VaultResult<LibraryTree> {
        self.db.get_library_tree()
    }

    pub fn get_vault_stats(&self) -> VaultResult<VaultStats> {
        self.db.get_vault_stats()
    }

    pub fn create_version(
        &self,
        input: CreateVersionInput,
    ) -> VaultResult<(Version, Vec<VersionFile>)> {
        versioning::create_version(&self.db, &self.cas, input, true)
    }

    pub fn commit_staged_version(
        &self,
        input: CreateVersionInput,
        staged: Vec<StagedVersionFile>,
    ) -> VaultResult<(Version, Vec<VersionFile>)> {
        versioning::commit_staged_version(&self.db, input, staged, true)
    }

    pub fn create_version_from_dir(
        &self,
        variant_id: &str,
        dir: &Path,
        branch_name: Option<String>,
        version_label: Option<String>,
        message: String,
        is_release: bool,
        pmx_stats: Option<PmxQuickStats>,
    ) -> VaultResult<(Version, Vec<VersionFile>)> {
        let files = collect_directory_files(dir)?;
        self.create_version(CreateVersionInput {
            variant_id: variant_id.to_string(),
            parent_version_id: None,
            branch_name,
            version_label,
            message,
            is_release,
            source_type: SourceType::Snapshot,
            source_ref: None,
            thumbnail_path: None,
            pmx_stats,
            files,
        })
    }

    pub fn diff_versions(
        &self,
        from_version_id: &str,
        to_version_id: &str,
    ) -> VaultResult<ManifestDiff> {
        versioning::diff_versions(&self.db, from_version_id, to_version_id)
    }

    pub fn restore_version(
        &self,
        version_id: &str,
        options: RestoreOptions,
    ) -> VaultResult<RestoreReport> {
        versioning::restore_version(&self.db, &self.cas, version_id, options)
    }

    pub fn set_version_release(&self, version_id: &str, is_release: bool) -> VaultResult<Version> {
        self.db.set_version_release(version_id, is_release)
    }

    pub fn verify_vault(&self) -> VaultResult<VaultVerifyReport> {
        versioning::verify_vault(&self.db, &self.cas)
    }

    pub fn snapshot_verify_targets(&self) -> VaultResult<Vec<VerifyTarget>> {
        versioning::snapshot_verify_targets(&self.db)
    }

    pub fn snapshot_commit_verify_targets(
        &self,
        commit_id: &str,
        only_paths: Option<&[String]>,
    ) -> VaultResult<CommitVerifySnapshot> {
        versioning::snapshot_commit_verify_targets(&self.db, commit_id, only_paths)
    }

    pub fn verify_commit(
        &self,
        commit_id: &str,
        mode: CommitVerifyMode,
        only_paths: Option<&[String]>,
        concurrency: Option<usize>,
    ) -> VaultResult<CommitVerifyReport> {
        versioning::verify_commit(&self.db, &self.cas, commit_id, mode, only_paths, concurrency)
    }

    pub fn garbage_collect(&self) -> VaultResult<GcReport> {
        versioning::garbage_collect(&self.db, &self.cas)
    }

    pub fn read_blob(&self, hash: &str) -> VaultResult<Vec<u8>> {
        let handle = open_archived_file(&self.db, &self.cas, hash)?;
        handle.read_all()
    }

    pub fn open_archived_file(&self, file_hash: &str) -> VaultResult<ArchivedFileHandle> {
        open_archived_file(&self.db, &self.cas, file_hash)
    }

    pub fn list_assets(&self) -> VaultResult<Vec<AssetRecord>> {
        self.db.list_assets()
    }

    pub fn list_assets_by_kind(&self, kind: &str) -> VaultResult<Vec<AssetRecord>> {
        self.db.list_assets_by_kind(kind)
    }

    pub fn get_blob_image_meta(
        &self,
        blake3_hash: &str,
    ) -> VaultResult<Option<BlobImageMetaRecord>> {
        self.db.get_blob_image_meta(blake3_hash)
    }

    pub fn get_blob_image_meta_batch(
        &self,
        blake3_hashes: &[String],
    ) -> VaultResult<std::collections::HashMap<String, BlobImageMetaRecord>> {
        self.db.get_blob_image_meta_batch(blake3_hashes)
    }

    pub fn upsert_blob_image_meta(
        &self,
        blake3_hash: &str,
        width: Option<u32>,
        height: Option<u32>,
        format: Option<&str>,
        mime: Option<&str>,
    ) -> VaultResult<()> {
        self.db
            .upsert_blob_image_meta(blake3_hash, width, height, format, mime)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_blob_preview_glb(
        &self,
        source_blake3_hash: &str,
        glb_blake3_hash: &str,
        vertex_count: u64,
        face_count: u64,
        file_size: u64,
        generator: &str,
    ) -> VaultResult<BlobPreviewGlbRecord> {
        self.db.upsert_blob_preview_glb(
            source_blake3_hash,
            glb_blake3_hash,
            vertex_count,
            face_count,
            file_size,
            generator,
        )
    }

    pub fn get_blob_preview_glb(
        &self,
        source_blake3_hash: &str,
    ) -> VaultResult<Option<BlobPreviewGlbRecord>> {
        self.db.get_blob_preview_glb(source_blake3_hash)
    }

    pub fn list_all_blob_preview_glbs(&self) -> VaultResult<Vec<BlobPreviewGlbRecord>> {
        self.db.list_all_blob_preview_glbs()
    }

    pub fn delete_blob_preview_glb(&self, source_blake3_hash: &str) -> VaultResult<bool> {
        self.db.delete_blob_preview_glb(source_blake3_hash)
    }

    pub fn upsert_commit_dependency_by_role(
        &self,
        owner_commit_id: &str,
        role: &str,
        dep: &DependencyRecord,
    ) -> VaultResult<DependencyRecord> {
        self.db
            .upsert_commit_dependency_by_role(owner_commit_id, role, dep)
    }

    pub fn list_dependents_by_target_commit(
        &self,
        target_commit_id: &str,
        role_filter: Option<&str>,
    ) -> VaultResult<Vec<DependencyRecord>> {
        self.db
            .list_dependents_by_target_commit(target_commit_id, role_filter)
    }

    pub fn list_parts_wardrobe_filtered(
        &self,
        filter: &PartWardrobeFilter<'_>,
    ) -> VaultResult<Vec<PartWardrobeItem>> {
        self.db.list_parts_wardrobe_filtered(filter)
    }

    pub fn get_asset(&self, id_or_variant: &str) -> VaultResult<AssetRecord> {
        self.db.get_asset_record(id_or_variant)
    }

    pub fn get_asset_graph(&self, id_or_variant: &str) -> VaultResult<AssetGraphResponse> {
        v2_engine::get_asset_graph(&self.db, &self.cas, id_or_variant)
    }

    pub fn create_ref(
        &self,
        id_or_variant: &str,
        kind: RefKind,
        name: &str,
        from_commit_id: &str,
        is_protected: bool,
    ) -> VaultResult<RefRecord> {
        v2_engine::create_ref(
            &self.db,
            id_or_variant,
            kind,
            name,
            from_commit_id,
            is_protected,
        )
    }

    pub fn delete_ref(
        &self,
        id_or_variant: &str,
        kind: RefKind,
        name: &str,
    ) -> VaultResult<()> {
        v2_engine::delete_ref(&self.db, id_or_variant, kind, name)
    }

    pub fn create_commit_v2(&self, input: CreateCommitV2Input) -> VaultResult<CreateCommitV2Result> {
        v2_engine::create_commit_v2(&self.db, &self.cas, input)
    }

    pub fn commit_staged_v2(
        &self,
        input: CreateCommitV2Input,
        staged: Vec<StagedCommitV2File>,
    ) -> VaultResult<CreateCommitV2Result> {
        v2_engine::commit_staged_v2(&self.db, &self.cas, input, staged)
    }

    pub fn preview_merge(
        &self,
        asset_id: &str,
        source_ref_or_commit: &str,
        target_branch: &str,
    ) -> VaultResult<MergePreviewResponse> {
        v2_engine::preview_merge(&self.db, asset_id, source_ref_or_commit, target_branch)
    }

    pub fn commit_merge(&self, input: MergeCommitInput) -> VaultResult<MergeCommitResult> {
        v2_engine::commit_merge(&self.db, &self.cas, input)
    }

    pub fn get_commit_manifest(&self, commit_id: &str) -> VaultResult<CommitManifestResponse> {
        v2_engine::get_commit_manifest(&self.db, &self.cas, commit_id)
    }

    // -------------------------------------------------------------------------
    // Parts-Driven Composable Branches & Saved Assemblies
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_branch_composition(
        &self,
        asset_id: &str,
        branch_name: &str,
        base_asset_id: &str,
        base_branch_name: &str,
        compose_mode: BranchComposeMode,
        auto_sync: bool,
        preserve_local_overlays: bool,
        slots: &[BranchCompositionSlotInput],
    ) -> VaultResult<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)> {
        self.db.upsert_branch_composition(
            asset_id,
            branch_name,
            base_asset_id,
            base_branch_name,
            compose_mode,
            auto_sync,
            preserve_local_overlays,
            slots,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_branch_composition_with_role(
        &self,
        asset_id: &str,
        branch_name: &str,
        base_asset_id: &str,
        base_branch_name: &str,
        branch_role: BranchRole,
        compose_mode: BranchComposeMode,
        auto_sync: bool,
        preserve_local_overlays: bool,
        slots: &[BranchCompositionSlotInput],
    ) -> VaultResult<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)> {
        self.db.upsert_branch_composition_with_role(
            asset_id,
            branch_name,
            base_asset_id,
            base_branch_name,
            branch_role,
            compose_mode,
            auto_sync,
            preserve_local_overlays,
            slots,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_branch_composition_with_recipe(
        &self,
        asset_id: &str,
        branch_name: &str,
        base_asset_id: &str,
        base_branch_name: &str,
        branch_role: BranchRole,
        compose_mode: BranchComposeMode,
        auto_sync: bool,
        preserve_local_overlays: bool,
        recipe: Option<&AssemblyRecipeV1>,
        slots: &[BranchCompositionSlotInput],
    ) -> VaultResult<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)> {
        self.db.upsert_branch_composition_with_recipe(
            asset_id,
            branch_name,
            base_asset_id,
            base_branch_name,
            branch_role,
            compose_mode,
            auto_sync,
            preserve_local_overlays,
            recipe,
            slots,
        )
    }

    pub fn update_branch_composition_recipe(
        &self,
        composition_id: &str,
        recipe: Option<&AssemblyRecipeV1>,
    ) -> VaultResult<BranchCompositionRecord> {
        self.db
            .update_branch_composition_recipe(composition_id, recipe)
    }

    pub fn upsert_synced_branch_composition(
        &self,
        input: &SyncedBranchCompositionInput,
    ) -> VaultResult<(
        BranchCompositionRecord,
        Vec<BranchCompositionSlotRecord>,
        Vec<String>,
    )> {
        self.db.upsert_synced_branch_composition(input)
    }

    pub fn get_part_slot_registry(&self) -> VaultResult<Vec<PartSlotDefinition>> {
        self.db.get_part_slot_registry()
    }

    pub fn save_part_slot_registry(
        &self,
        slots: &[PartSlotDefinition],
    ) -> VaultResult<Vec<PartSlotDefinition>> {
        self.db.save_part_slot_registry(slots)
    }

    pub fn list_assembly_slots_for_commit(
        &self,
        owner_commit_id: &str,
    ) -> VaultResult<Vec<AssemblySlotRecord>> {
        self.db.list_assembly_slots_for_commit(owner_commit_id)
    }

    pub fn replace_assembly_slots_for_commit(
        &self,
        owner_commit_id: &str,
        slots: &[AssemblySlotRecord],
    ) -> VaultResult<()> {
        self.db
            .replace_assembly_slots_for_commit(owner_commit_id, slots)
    }

    pub fn replace_commit_dependencies_for_commit(
        &self,
        owner_commit_id: &str,
        deps: &[DependencyRecord],
    ) -> VaultResult<()> {
        self.db
            .replace_commit_dependencies_for_commit(owner_commit_id, deps)
    }

    pub fn part_occurrence_exists(&self, occurrence_id: &str) -> VaultResult<bool> {
        self.db.part_occurrence_exists(occurrence_id)
    }

    pub fn commit_exists(&self, commit_id: &str) -> VaultResult<bool> {
        self.db.commit_exists(commit_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resolve_asset_id_by_commit_or_names(
        &self,
        preferred_id: &str,
        asset_kind: &str,
        asset_name: &str,
        character_name: Option<&str>,
        skin_name: Option<&str>,
        variant_name: Option<&str>,
        hint_commit_id: Option<&str>,
    ) -> VaultResult<Option<String>> {
        self.db.resolve_asset_id_by_commit_or_names(
            preferred_id,
            asset_kind,
            asset_name,
            character_name,
            skin_name,
            variant_name,
            hint_commit_id,
        )
    }

    pub fn get_branch_composition(
        &self,
        composition_id: &str,
    ) -> VaultResult<Option<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)>> {
        self.db.get_branch_composition(composition_id)
    }

    pub fn get_branch_composition_summary(
        &self,
        composition_id: &str,
    ) -> VaultResult<BranchCompositionSummary> {
        v2_engine::get_branch_composition_summary(&self.db, composition_id)
    }

    pub fn list_branch_compositions_for_asset(
        &self,
        asset_id_or_variant: &str,
    ) -> VaultResult<Vec<BranchCompositionSummary>> {
        v2_engine::list_branch_compositions_with_drift(&self.db, asset_id_or_variant)
    }

    pub fn list_dependent_branch_compositions(
        &self,
        base_asset_id_or_variant: &str,
        base_branch_name: Option<&str>,
    ) -> VaultResult<Vec<DependentBranchSummary>> {
        v2_engine::list_dependent_branches_with_drift(
            &self.db,
            base_asset_id_or_variant,
            base_branch_name,
        )
    }

    pub fn delete_branch_composition(&self, composition_id: &str) -> VaultResult<bool> {
        self.db.delete_branch_composition(composition_id)
    }

    pub fn update_branch_composition_sync_state(
        &self,
        composition_id: &str,
        last_synced_base_commit_id: Option<&str>,
        last_synced_branch_commit_id: Option<&str>,
        last_sync_status: &str,
        last_sync_message: &str,
        last_sync_report: Option<&serde_json::Value>,
    ) -> VaultResult<BranchCompositionRecord> {
        self.db.update_branch_composition_sync_state(
            composition_id,
            last_synced_base_commit_id,
            last_synced_branch_commit_id,
            last_sync_status,
            last_sync_message,
            last_sync_report,
        )
    }

    pub fn list_saved_assemblies(&self) -> VaultResult<Vec<SavedAssemblySummary>> {
        self.db.list_saved_assemblies()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_commit_from_entries(
        &self,
        asset_id_or_variant: &str,
        branch_name: &str,
        parent_commit_ids: &[String],
        version_label: Option<&str>,
        message: &str,
        is_release: bool,
        source_ref: Option<&str>,
        entries: Vec<SynthesizedCommitEntry>,
    ) -> VaultResult<CreateCommitV2Result> {
        v2_engine::create_commit_from_entries(
            &self.db,
            &self.cas,
            asset_id_or_variant,
            branch_name,
            parent_commit_ids,
            version_label,
            message,
            is_release,
            source_ref,
            entries,
        )
    }

    // -------------------------------------------------------------------------
    // M3 / M3G Chunked Storage, Global Stats, Estimate & Root-Tracing GC
    // -------------------------------------------------------------------------

    pub fn check_chunks(&self, hashes: &[String]) -> VaultResult<(Vec<String>, Vec<String>)> {
        let mut existing = Vec::new();
        let mut missing = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for raw_hash in hashes {
            let h = raw_hash.trim().to_ascii_lowercase();
            if h.is_empty() || !seen.insert(h.clone()) {
                continue;
            }
            if let Some((_path, codec, stored_size)) = self.cas.locate_existing_chunk(&h)? {
                if self.db.get_chunk(&h)?.is_none() {
                    let raw_size = self
                        .cas
                        .read_chunk_bytes_verified(&h, Some(codec))
                        .map(|b| b.len() as u64)
                        .unwrap_or(stored_size);
                    let _ = self
                        .db
                        .ensure_chunk_present(&h, raw_size, stored_size, codec);
                }
                existing.push(h);
            } else {
                missing.push(h);
            }
        }
        Ok((existing, missing))
    }

    pub fn put_verified_chunk(
        &self,
        expected_hash: &str,
        raw_data: &[u8],
        try_compress: bool,
    ) -> VaultResult<(StoredChunkInfo, bool)> {
        let info = self
            .cas
            .put_chunk_verified(expected_hash, raw_data, try_compress)?;
        let db_existed = self.db.ensure_chunk_present(
            &info.chunk_hash,
            info.raw_size,
            info.stored_size,
            info.codec,
        )?;
        let existed = info.deduplicated && db_existed;
        Ok((info, existed))
    }

    pub fn read_chunk_verified(&self, chunk_hash: &str) -> VaultResult<Vec<u8>> {
        let codec = self.db.get_chunk(chunk_hash)?.map(|c| c.codec);
        self.cas.read_chunk_bytes_verified(chunk_hash, codec)
    }

    pub fn storage_stats_v2(&self) -> VaultResult<StorageStatsResponse> {
        storage_v2::compute_storage_stats(&self.db, &self.cas)
    }

    pub fn storage_stats_v2_db_part(&self) -> VaultResult<StorageStatsResponse> {
        storage_v2::compute_storage_stats_db_part(&self.db)
    }

    pub fn estimate_storage_v2(
        &self,
        req: &StorageEstimateRequest,
    ) -> VaultResult<StorageEstimateResponse> {
        storage_v2::estimate_storage(&self.db, &self.cas, req)
    }

    pub fn gc_v2(&self, dry_run: bool) -> VaultResult<GcV2Report> {
        storage_v2::root_tracing_gc(&self.db, &self.cas, dry_run)
    }

    pub fn gc_v2_with_pins(
        &self,
        dry_run: bool,
        pinned_hashes: &std::collections::HashSet<String>,
    ) -> VaultResult<GcV2Report> {
        storage_v2::root_tracing_gc_with_options(
            &self.db,
            &self.cas,
            dry_run,
            pinned_hashes,
            storage_v2::ORPHAN_DISK_GRACE,
        )
    }

    pub fn sweep_unreferenced_storage(&self) -> VaultResult<ReclaimSummary> {
        storage_v2::sweep_unreferenced_storage(&self.db, &self.cas)
    }

    pub fn sweep_unreferenced_storage_with_options(
        &self,
        pinned_hashes: &std::collections::HashSet<String>,
        explicitly_released_files: Option<&std::collections::HashSet<String>>,
        in_flight_grace: std::time::Duration,
    ) -> VaultResult<ReclaimSummary> {
        storage_v2::sweep_unreferenced_storage_with_options(
            &self.db,
            &self.cas,
            pinned_hashes,
            explicitly_released_files,
            in_flight_grace,
        )
    }

    pub fn delete_history_versions(
        &self,
        input: &DeleteVersionsInput,
    ) -> VaultResult<DeleteVersionsReport> {
        storage_v2::delete_history_versions(&self.db, &self.cas, input)
    }

    pub fn delete_history_versions_with_pins(
        &self,
        input: &DeleteVersionsInput,
        pinned_hashes: &std::collections::HashSet<String>,
    ) -> VaultResult<DeleteVersionsReport> {
        storage_v2::delete_history_versions_with_pins(&self.db, &self.cas, input, pinned_hashes)
    }

    // -------------------------------------------------------------------------
    // M2W Personal Workspace Operations
    // -------------------------------------------------------------------------

    pub fn bind_or_fetch_working_copy(
        &self,
        input: BindOrFetchInput,
        remote_ctx: &RemoteVerificationContext,
    ) -> VaultResult<(WorkspaceRecord, WorkingCopyRecord, WorkspaceCopyStatusResponse)> {
        workspace::bind_or_fetch_working_copy(&self.db, &self.cas, input, remote_ctx)
    }

    pub fn get_workspace_status(
        &self,
        copy_id_or_ws: &str,
        force_hash_verify: bool,
        remote_ctx: &RemoteVerificationContext,
    ) -> VaultResult<WorkspaceCopyStatusResponse> {
        workspace::compute_workspace_status(&self.db, &self.cas, copy_id_or_ws, force_hash_verify, remote_ctx)
    }

    pub fn submit_workspace_changes<F>(
        &self,
        copy_id_or_ws: &str,
        input: WorkspaceSubmitInput,
        remote_ctx: &RemoteVerificationContext,
        store_file_fn: F,
    ) -> VaultResult<WorkspaceSubmitResult>
    where
        F: FnMut(&VaultDb, &CasStore, &Path) -> VaultResult<(String, u64, u64)>,
    {
        workspace::submit_workspace_changes(
            &self.db,
            &self.cas,
            copy_id_or_ws,
            input,
            remote_ctx,
            store_file_fn,
        )
    }

    pub fn create_shelf(
        &self,
        copy_id_or_ws: &str,
        input: CreateShelfInput,
        remote_ctx: &RemoteVerificationContext,
    ) -> VaultResult<ShelfRecord> {
        workspace::create_shelf(&self.db, &self.cas, copy_id_or_ws, input, remote_ctx)
    }

    pub fn apply_shelf(
        &self,
        copy_id_or_ws: &str,
        shelf_id: &str,
        drop_after_apply: bool,
        remote_ctx: &RemoteVerificationContext,
    ) -> VaultResult<WorkspaceCopyStatusResponse> {
        workspace::apply_shelf(
            &self.db,
            &self.cas,
            copy_id_or_ws,
            shelf_id,
            drop_after_apply,
            remote_ctx,
        )
    }

    pub fn build_workspace_action_plan(
        &self,
        copy_id_or_ws: &str,
        input: PlanWorkspaceActionInput,
        remote_ctx: &RemoteVerificationContext,
    ) -> VaultResult<WorkspaceActionPlanResponse> {
        workspace::build_workspace_action_plan(&self.db, &self.cas, copy_id_or_ws, input, remote_ctx)
    }

    pub fn apply_workspace_action_plan(
        &self,
        plan: &WorkspaceActionPlanResponse,
        remote_ctx: &RemoteVerificationContext,
    ) -> VaultResult<WorkspaceApplyResult> {
        workspace::apply_workspace_action_plan(&self.db, &self.cas, plan, remote_ctx)
    }

    /// Checks which BLAKE3 hashes already exist on disk in this vault's CAS.
    pub fn check_blobs(&self, hashes: &[String]) -> VaultResult<(Vec<String>, Vec<String>)> {
        let mut existing = Vec::new();
        let mut missing = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for raw_hash in hashes {
            let h = raw_hash.trim().to_ascii_lowercase();
            if h.is_empty() || !seen.insert(h.clone()) {
                continue;
            }
            if let Some((_path, comp, stored_size)) = self.cas.locate_existing_blob(&h)? {
                // Ensure DB metadata knows about the on-disk blob
                if self.db.get_blob(&h)?.is_none() {
                    let raw_size = self
                        .cas
                        .read_blob_bytes(&h, Some(comp))
                        .map(|b| b.len() as u64)
                        .unwrap_or(stored_size);
                    let _ = self.db.ensure_blob_present(&h, raw_size, stored_size, comp);
                }
                existing.push(h);
            } else {
                missing.push(h);
            }
        }
        Ok((existing, missing))
    }

    /// Verifies BLAKE3(data) == expected_hash, stores into CAS, and records in SQLite `blobs`.
    /// Returns `(StoredBlobInfo, existed_before)`.
    pub fn put_verified_blob(
        &self,
        expected_hash: &str,
        data: &[u8],
    ) -> VaultResult<(StoredBlobInfo, bool)> {
        let info = self.cas.put_bytes_verified(expected_hash, data)?;
        let db_existed = self.db.ensure_blob_present(
            &info.blake3_hash,
            info.raw_size,
            info.stored_size,
            info.compression,
        )?;
        let existed = info.deduplicated && db_existed;
        Ok((info, existed))
    }

    /// Streams and verifies a staged temp file into CAS, recording metadata in SQLite `blobs`.
    /// Returns `(StoredBlobInfo, existed_before)`.
    pub fn put_verified_blob_file(
        &self,
        expected_hash: &str,
        source_path: &Path,
        precompressed_zstd: bool,
        expected_raw_size: Option<u64>,
    ) -> VaultResult<(StoredBlobInfo, bool)> {
        let info = self.cas.put_blob_file_verified(
            expected_hash,
            source_path,
            precompressed_zstd,
            expected_raw_size,
        )?;
        let db_existed = self.db.ensure_blob_present(
            &info.blake3_hash,
            info.raw_size,
            info.stored_size,
            info.compression,
        )?;
        let existed = info.deduplicated && db_existed;
        Ok((info, existed))
    }

    /// Locates all referenced blobs on disk completely lock-free before committing a synced version.
    pub fn locate_synced_version_blobs(
        cas: &CasStore,
        files: Vec<SyncVersionFilePayload>,
    ) -> VaultResult<Vec<(SyncVersionFilePayload, String, CompressionKind, u64)>> {
        let mut resolved_blobs: Vec<(SyncVersionFilePayload, String, CompressionKind, u64)> =
            Vec::with_capacity(files.len());
        let mut missing_hashes = Vec::new();
        for f in files {
            let norm_rel = normalize_rel_path(&f.rel_path)?;
            let h = f.blake3_hash.trim().to_ascii_lowercase();
            match cas.locate_existing_blob(&h)? {
                Some((_path, comp, stored_size)) => {
                    resolved_blobs.push((
                        SyncVersionFilePayload {
                            rel_path: norm_rel,
                            blake3_hash: h.clone(),
                            ..f
                        },
                        h,
                        comp,
                        stored_size,
                    ));
                }
                None => missing_hashes.push(h),
            }
        }
        if !missing_hashes.is_empty() {
            return Err(VaultError::InvalidArgument(format!(
                "Missing {} blob(s) in CAS before sync receive: {}",
                missing_hashes.len(),
                missing_hashes.join(", ")
            )));
        }
        Ok(resolved_blobs)
    }

    /// Idempotently ingests a synced version manifest whose blobs are already present in CAS.
    pub fn receive_synced_version(
        &self,
        mut payload: SyncReceiveVersionPayload,
    ) -> VaultResult<SyncReceiveVersionResult> {
        if payload.version_id.trim().is_empty() {
            return Err(VaultError::InvalidArgument(
                "versionId cannot be empty".to_string(),
            ));
        }

        // Idempotency check: if version already exists in this vault, return cleanly (and self-heal asset_kind).
        if let Ok(existing_ver) = self.db.get_version(&payload.version_id) {
            self.maybe_self_heal_sync_asset_kind(
                &existing_ver.variant_id,
                payload.asset_kind.as_deref(),
            );
            return Ok(SyncReceiveVersionResult {
                version_id: existing_ver.id,
                variant_id: existing_ver.variant_id,
                synced: true,
                already_existed: true,
            });
        }

        let files = std::mem::take(&mut payload.files);
        let resolved_blobs = Self::locate_synced_version_blobs(&self.cas, files)?;
        self.receive_synced_version_with_resolved(payload, resolved_blobs)
    }

    /// Commits a synced version manifest whose blobs were already located on disk lock-free.
    pub fn receive_synced_version_with_resolved(
        &self,
        payload: SyncReceiveVersionPayload,
        resolved_blobs: Vec<(SyncVersionFilePayload, String, CompressionKind, u64)>,
    ) -> VaultResult<SyncReceiveVersionResult> {
        if payload.version_id.trim().is_empty() {
            return Err(VaultError::InvalidArgument(
                "versionId cannot be empty".to_string(),
            ));
        }

        // Idempotency check: if version already exists in this vault, return cleanly (and self-heal asset_kind).
        if let Ok(existing_ver) = self.db.get_version(&payload.version_id) {
            self.maybe_self_heal_sync_asset_kind(
                &existing_ver.variant_id,
                payload.asset_kind.as_deref(),
            );
            return Ok(SyncReceiveVersionResult {
                version_id: existing_ver.id,
                variant_id: existing_ver.variant_id,
                synced: true,
                already_existed: true,
            });
        }

        let mut role_counts = FileRoleCounts::default();
        for (f, _, _, _) in &resolved_blobs {
            role_counts.increment(f.role);
        }

        let work_dir = if payload.variant_work_dir.trim().is_empty() {
            format!(
                "synced/{}/{}/{}",
                payload.character_name, payload.skin_name, payload.variant_name
            )
        } else {
            payload.variant_work_dir.clone()
        };

        let clean_thumb = payload
            .thumbnail_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let ch = self.db.upsert_character(
            &payload.character_name,
            None,
            if payload.character_notes.is_empty() {
                None
            } else {
                Some(&payload.character_notes)
            },
            clean_thumb,
        )?;
        let sk = self.db.upsert_skin(
            &ch.id,
            &payload.skin_name,
            if payload.skin_description.is_empty() {
                None
            } else {
                Some(&payload.skin_description)
            },
            None,
        )?;
        let var = self.db.upsert_variant(
            &sk.id,
            &payload.variant_name,
            &work_dir,
            clean_thumb,
            if payload.variant_tags.is_empty() {
                None
            } else {
                Some(&payload.variant_tags)
            },
            payload.pmx_stats.as_ref(),
            Some(&role_counts),
            None,
        )?;

        if let Some(clean_k) = normalize_sync_asset_kind(payload.asset_kind.as_deref()) {
            if let Ok((asset_id, _)) = self.db.resolve_asset_ids(&var.id) {
                let existing_is_model = self
                    .db
                    .get_asset_record(&asset_id)
                    .map(|a| a.kind == "model")
                    .unwrap_or(true);
                if clean_k != "model" || existing_is_model {
                    self.db.set_asset_kind(&asset_id, clean_k)?;
                }
            }
        }

        // Preserve parent link only if parent version already exists in this vault (avoids FK error on out-of-order push).
        let parent_version_id = payload
            .parent_version_id
            .as_deref()
            .filter(|pid| self.db.get_version(pid).is_ok())
            .map(ToOwned::to_owned);

        let mut total_raw_size: u64 = 0;
        let mut total_stored_size: u64 = 0;
        let mut seen_hashes = std::collections::HashSet::new();
        let mut vf_records: Vec<(VersionFile, CompressionKind, u64)> =
            Vec::with_capacity(resolved_blobs.len());

        for (f, hash, comp, blob_stored_size) in resolved_blobs {
            let already_refd = seen_hashes.contains(&hash)
                || self
                    .db
                    .get_blob(&hash)?
                    .map(|b| b.ref_count > 0)
                    .unwrap_or(false);
            seen_hashes.insert(hash.clone());
            let inc_stored = if already_refd { 0 } else { blob_stored_size };
            total_raw_size += f.raw_size;
            total_stored_size += inc_stored;

            vf_records.push((
                VersionFile {
                    id: uuid::Uuid::new_v4().to_string(),
                    version_id: payload.version_id.clone(),
                    rel_path: f.rel_path,
                    abs_source_path: f.abs_source_path,
                    role: f.role,
                    blake3_hash: hash,
                    raw_size: f.raw_size,
                    stored_size: inc_stored,
                    mtime: f.mtime,
                },
                comp,
                blob_stored_size,
            ));
        }

        let created_at = payload
            .created_at
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());

        let version = Version {
            id: payload.version_id.clone(),
            variant_id: var.id.clone(),
            parent_version_id,
            branch_name: if payload.branch_name.trim().is_empty() {
                DEFAULT_BRANCH.to_string()
            } else {
                payload.branch_name
            },
            version_label: payload.version_label,
            message: payload.message,
            is_release: payload.is_release,
            source_type: payload.source_type,
            source_ref: payload.source_ref,
            thumbnail_path: var.thumbnail_path.clone(),
            total_raw_size,
            total_stored_size,
            file_count: vf_records.len() as u64,
            pmx_stats: payload.pmx_stats.clone(),
            created_at,
            sync_state: CommitSyncState::Complete,
            origin_node_id: String::new(),
            origin_node_name: String::new(),
            uploaded_files: vf_records.len() as u64,
            total_files: vf_records.len() as u64,
            uploaded_bytes: total_raw_size,
            total_bytes: total_raw_size,
            sync_updated_at: String::new(),
        };

        let conn = self.db.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            self.db.insert_version(&version)?;
            if let Some(ref pid) = version.parent_version_id {
                self.db
                    .insert_commit_parents(&version.id, std::slice::from_ref(pid))?;
            }
            for (vf, comp, blob_stored_size) in vf_records {
                self.db
                    .record_blob_ref(&vf.blake3_hash, vf.raw_size, blob_stored_size, comp)?;
                self.db.insert_version_file(&vf)?;
            }
            if version.branch_name != SAFETY_BACKUP_BRANCH {
                if let Ok((asset_id, _)) = self.db.resolve_asset_ids(&var.id) {
                    let _ = self.db.advance_branch_ref(
                        &asset_id,
                        &version.branch_name,
                        &version.id,
                        "sync_receive",
                    );
                }
            }
            self.db.update_variant_active_version(
                &var.id,
                Some(&version.id),
                payload.pmx_stats.as_ref(),
                clean_thumb,
            )?;
            Ok(())
        })();

        match tx_res {
            Ok(()) => {
                conn.execute_batch("COMMIT")?;
                Ok(SyncReceiveVersionResult {
                    version_id: version.id,
                    variant_id: var.id,
                    synced: true,
                    already_existed: false,
                })
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    fn maybe_self_heal_sync_asset_kind(&self, variant_id: &str, raw_kind: Option<&str>) {
        if let Some(clean_k) = normalize_sync_asset_kind(raw_kind) {
            if clean_k != "model" {
                if let Ok((asset_id, _)) = self.db.resolve_asset_ids(variant_id) {
                    if let Ok(existing_asset) = self.db.get_asset_record(&asset_id) {
                        if existing_asset.kind == "model" {
                            let _ = self.db.set_asset_kind(&asset_id, clean_k);
                        }
                    }
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Skill & Lesson Hub
    // -------------------------------------------------------------------------

    pub fn upsert_skill_revision(
        &self,
        input: UpsertSkillRevisionInput,
    ) -> VaultResult<SkillPushResult> {
        skills_hub::upsert_skill_revision(&self.db, &self.cas, input)
    }

    pub fn get_skill_detail(&self, slug: &str, include_deleted: bool) -> VaultResult<SkillDetail> {
        skills_hub::get_skill_detail(&self.db, &self.cas, slug, include_deleted)
    }

    pub fn read_skill_file_bytes(
        &self,
        slug: &str,
        rel_path: &str,
    ) -> VaultResult<(SkillRevisionFileRecord, Vec<u8>)> {
        skills_hub::read_skill_file_bytes(&self.db, &self.cas, slug, rel_path)
    }

    pub fn list_skills(
        &self,
        query: Option<&str>,
        scope: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<SkillSummary>> {
        self.db.list_skills(query, scope, include_deleted)
    }

    pub fn search_skills(
        &self,
        query: &str,
        scope: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<SkillSummary>> {
        self.db.search_skills(query, scope, include_deleted)
    }

    pub fn soft_delete_skill(&self, slug: &str, actor_node: &str) -> VaultResult<String> {
        self.db.soft_delete_skill(slug, actor_node)
    }

    pub fn get_skills_manifest(&self, scope: Option<&str>) -> VaultResult<SkillManifestResponse> {
        self.db.get_skills_manifest(scope)
    }

    pub fn record_lesson(&self, input: RecordLessonInput) -> VaultResult<RecordLessonResult> {
        self.db.record_lesson(input)
    }

    pub fn list_skill_lessons(
        &self,
        query: Option<&str>,
        scope: Option<&str>,
        tier: Option<LessonTier>,
        status: Option<LessonStatus>,
        include_global: bool,
        limit: usize,
    ) -> VaultResult<Vec<SkillLessonRecord>> {
        self.db
            .list_skill_lessons(query, scope, tier, status, include_global, limit)
    }

    pub fn search_skill_lessons(
        &self,
        query: &str,
        scope: Option<&str>,
        tier: Option<LessonTier>,
        status: Option<LessonStatus>,
        include_global: bool,
        limit: usize,
    ) -> VaultResult<Vec<SkillLessonRecord>> {
        self.db
            .search_skill_lessons(query, scope, tier, status, include_global, limit)
    }

    pub fn list_lesson_candidates(
        &self,
        scope: Option<&str>,
        status: Option<LessonCandidateStatus>,
    ) -> VaultResult<Vec<SkillLessonCandidateRecord>> {
        self.db.list_lesson_candidates(scope, status)
    }

    pub fn review_lesson_candidate(
        &self,
        candidate_id: &str,
        input: ReviewLessonCandidateInput,
    ) -> VaultResult<ReviewLessonCandidateResult> {
        self.db.review_lesson_candidate(candidate_id, input)
    }

    pub fn list_skill_audit_logs(&self, limit: usize) -> VaultResult<Vec<SkillAuditLogRecord>> {
        self.db.list_skill_audit_logs(limit)
    }

    pub fn compute_skill_budget(&self, scope: Option<&str>) -> VaultResult<SkillBudgetSummary> {
        self.db.compute_skill_budget(scope)
    }

    pub fn create_skill_rating(
        &self,
        input: CreateSkillRatingInput,
    ) -> VaultResult<SkillRatingRecord> {
        self.db.create_skill_rating(input)
    }

    pub fn list_skill_ratings(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        limit: usize,
    ) -> VaultResult<Vec<SkillRatingRecord>> {
        self.db.list_skill_ratings(slug, revision_no, limit)
    }

    pub fn list_skill_updates(
        &self,
        scope_filter: Option<&str>,
        limit: usize,
    ) -> VaultResult<SkillUpdatesSummary> {
        self.db.list_skill_updates(scope_filter, limit)
    }

    // -------------------------------------------------------------------------
    // PE & Blender Tool/Plugin Bundles
    // -------------------------------------------------------------------------

    pub fn list_tool_bundles(
        &self,
        kind_filter: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<ToolBundleSummary>> {
        self.db.list_tool_bundles(kind_filter, include_deleted)
    }

    pub fn get_tool_bundle(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        include_deleted: bool,
    ) -> VaultResult<ToolBundleDetail> {
        self.db.get_tool_bundle(slug, revision_no, include_deleted)
    }

    pub fn upsert_tool_bundle_revision(
        &self,
        input: UpsertToolBundleRevisionInput,
    ) -> VaultResult<ToolBundleDetail> {
        self.db.upsert_tool_bundle_revision(input)
    }

    pub fn delete_tool_bundle(&self, slug: &str) -> VaultResult<bool> {
        self.db.delete_tool_bundle(slug)
    }

    pub fn list_tool_bundle_referenced_hashes(&self) -> VaultResult<std::collections::HashSet<String>> {
        self.db.list_tool_bundle_referenced_hashes()
    }

    // -------------------------------------------------------------------------
    // Production Projects Module (v0.3.0)
    // -------------------------------------------------------------------------

    pub fn list_projects(
        &self,
        project_type_filter: Option<&str>,
        status_filter: Option<&str>,
        query: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<ProjectSummary>> {
        self.db
            .list_projects(project_type_filter, status_filter, query, include_deleted)
    }

    pub fn list_project_refs_by_slug(&self, slug: &str) -> VaultResult<Vec<ProjectRefRecord>> {
        self.db.list_project_refs_by_slug(slug)
    }

    pub fn get_project(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        include_deleted: bool,
    ) -> VaultResult<ProjectDetail> {
        self.db.get_project(slug, revision_no, include_deleted)
    }

    pub fn get_project_detail(
        &self,
        slug: &str,
        revision_id: Option<&str>,
    ) -> VaultResult<ProjectDetail> {
        self.db.get_project_detail(slug, revision_id)
    }

    pub fn get_project_detail_with_options(
        &self,
        slug: &str,
        revision_id: Option<&str>,
        include_files: bool,
        files_offset: Option<usize>,
        files_limit: Option<usize>,
    ) -> VaultResult<ProjectDetail> {
        self.db.get_project_detail_with_options(
            slug,
            revision_id,
            include_files,
            files_offset,
            files_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn get_project_with_options(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        revision_id: Option<&str>,
        include_deleted: bool,
        include_files: bool,
        files_offset: Option<usize>,
        files_limit: Option<usize>,
    ) -> VaultResult<ProjectDetail> {
        self.db.get_project_with_options(
            slug,
            revision_no,
            revision_id,
            include_deleted,
            include_files,
            files_offset,
            files_limit,
        )
    }

    pub fn ensure_blobs_present_batch(
        &self,
        items: &[(String, u64, u64, CompressionKind)],
    ) -> VaultResult<()> {
        self.db.ensure_blobs_present_batch(items)
    }

    pub fn upsert_project_meta(
        &self,
        input: UpsertProjectMetaInput,
    ) -> VaultResult<ProjectSummary> {
        self.db.upsert_project_meta(input)
    }

    pub fn upsert_project_revision(
        &self,
        input: UpsertProjectRevisionInput,
    ) -> VaultResult<ProjectDetail> {
        self.db.upsert_project_revision(input)
    }

    pub fn delete_project(&self, slug: &str) -> VaultResult<bool> {
        self.db.delete_project(slug)
    }

    pub fn upsert_project_reference(
        &self,
        input: UpsertProjectReferenceInput,
    ) -> VaultResult<ProjectReferenceRecord> {
        self.db.upsert_project_reference(input)
    }

    pub fn delete_project_reference(
        &self,
        project_slug: &str,
        ref_id: &str,
    ) -> VaultResult<bool> {
        self.db.delete_project_reference(project_slug, ref_id)
    }

    pub fn check_project_dependencies(&self, slug: &str) -> VaultResult<ProjectDependencyReport> {
        self.db.check_project_dependencies(slug, &self.cas)
    }

    pub fn list_project_referenced_hashes(&self) -> VaultResult<std::collections::HashSet<String>> {
        self.db.list_project_referenced_hashes()
    }

    // -------------------------------------------------------------------------
    // Project Version Management (v0.4.0)
    // -------------------------------------------------------------------------

    pub fn create_project_ref(
        &self,
        slug: &str,
        input: CreateProjectRefInput,
    ) -> VaultResult<ProjectDetail> {
        self.db.create_project_ref(slug, input)
    }

    pub fn delete_project_ref(
        &self,
        slug: &str,
        kind: &str,
        name: &str,
    ) -> VaultResult<ProjectDetail> {
        self.db.delete_project_ref(slug, kind, name)
    }

    pub fn switch_project_branch(
        &self,
        slug: &str,
        branch_name: &str,
    ) -> VaultResult<ProjectDetail> {
        self.db.switch_project_branch(slug, branch_name)
    }

    pub fn update_project_revision(
        &self,
        slug: &str,
        revision_no: u64,
        input: UpdateProjectRevisionInput,
    ) -> VaultResult<ProjectDetail> {
        self.db.update_project_revision(slug, revision_no, input)
    }

    pub fn compare_project_revisions(
        &self,
        slug: &str,
        from_rev_no: u64,
        to_rev_no: u64,
    ) -> VaultResult<ProjectRevisionDiff> {
        self.db
            .compare_project_revisions(slug, from_rev_no, to_rev_no)
    }

    pub fn rollback_project_revision(
        &self,
        slug: &str,
        input: RollbackProjectRevisionInput,
    ) -> VaultResult<ProjectDetail> {
        self.db.rollback_project_revision(slug, input)
    }

    pub fn prune_project_revisions(
        &self,
        slug: &str,
        input: PruneProjectRevisionsInput,
    ) -> VaultResult<PruneProjectRevisionsResult> {
        self.db.prune_project_revisions(slug, input)
    }

    // -------------------------------------------------------------------------
    // Placeholder Commits & Multi-Site Edge Mirror
    // -------------------------------------------------------------------------

    pub fn get_edge_mirror_config(&self) -> VaultResult<EdgeMirrorConfig> {
        self.db.get_edge_mirror_config()
    }

    pub fn save_edge_mirror_config(
        &self,
        config: &EdgeMirrorConfig,
    ) -> VaultResult<EdgeMirrorConfig> {
        self.db.save_edge_mirror_config(config)
    }

    pub fn get_edge_mirror_state(&self) -> VaultResult<EdgeMirrorState> {
        self.db.get_edge_mirror_state()
    }

    pub fn save_edge_mirror_state(&self, state: &EdgeMirrorState) -> VaultResult<EdgeMirrorState> {
        self.db.save_edge_mirror_state(state)
    }

    pub fn create_placeholder_commit(
        &self,
        input: CreatePlaceholderCommitInput,
    ) -> VaultResult<CreatePlaceholderCommitResult> {
        self.db.create_placeholder_commit(&self.cas, input)
    }

    pub fn update_placeholder_progress(
        &self,
        commit_id: &str,
        update: PlaceholderProgressUpdate,
    ) -> VaultResult<PlaceholderProgressResult> {
        self.db.update_placeholder_progress(commit_id, update)
    }

    pub fn cancel_placeholder_commit(
        &self,
        commit_id: &str,
    ) -> VaultResult<CancelPlaceholderResult> {
        self.db.cancel_placeholder_commit(commit_id)
    }

    pub fn promote_placeholder_commit(&self, commit_id: &str) -> VaultResult<Version> {
        self.db.promote_placeholder_commit(commit_id)
    }

    pub fn list_placeholder_commits(&self) -> VaultResult<Vec<PlaceholderCommitSummary>> {
        self.db.list_placeholder_commits()
    }

    pub fn list_pending_commit_files(
        &self,
        commit_id: &str,
    ) -> VaultResult<Vec<PendingCommitFileRecord>> {
        self.db.list_pending_commit_files(commit_id)
    }

    pub fn create_or_update_remote_stub_commit(
        &self,
        input: RemoteStubCommitInput,
    ) -> VaultResult<Version> {
        self.db.create_or_update_remote_stub_commit(input)
    }

    pub fn promote_remote_stub_commit(&self, commit_id: &str) -> VaultResult<Version> {
        self.db.promote_remote_stub_commit(commit_id)
    }

    pub fn demote_commit_to_remote_stub(
        &self,
        commit_id: &str,
        origin_node_id: &str,
        origin_node_name: &str,
    ) -> VaultResult<Version> {
        self.db
            .demote_commit_to_remote_stub(commit_id, origin_node_id, origin_node_name)
    }

    pub fn touch_blob_lru(&self, blake3_hash: &str, pinned: Option<bool>) -> VaultResult<()> {
        self.db.touch_blob_lru(blake3_hash, pinned)
    }

    pub fn delete_blob_lru(&self, blake3_hash: &str) -> VaultResult<()> {
        self.db.delete_blob_lru(blake3_hash)
    }

    pub fn delete_blob_record_if_unreferenced(&self, blake3_hash: &str) -> VaultResult<bool> {
        self.db.delete_blob_record_if_unreferenced(blake3_hash)
    }

    pub fn list_evictable_blobs_lru(
        &self,
        local_node_id: &str,
        pinned_asset_ids: &[String],
        pinned_branches: &[String],
    ) -> VaultResult<Vec<BlobLruEntry>> {
        self.db
            .list_evictable_blobs_lru(local_node_id, pinned_asset_ids, pinned_branches)
    }

    pub fn list_evictable_blobs_lru_with_options(
        &self,
        local_node_id: &str,
        pinned_asset_ids: &[String],
        pinned_branches: &[String],
        protect_references: bool,
    ) -> VaultResult<Vec<BlobLruEntry>> {
        self.db.list_evictable_blobs_lru_with_options(
            local_node_id,
            pinned_asset_ids,
            pinned_branches,
            protect_references,
        )
    }

    pub fn get_catalog_delta_since(
        &self,
        since: Option<&str>,
        server_node_id: &str,
        server_node_name: &str,
    ) -> VaultResult<CatalogDeltaSummary> {
        self.db
            .get_catalog_delta_since(since, server_node_id, server_node_name)
    }

    pub fn get_catalog_delta_since_with_options(
        &self,
        since: Option<&str>,
        server_node_id: &str,
        server_node_name: &str,
        include_all_references: bool,
    ) -> VaultResult<CatalogDeltaSummary> {
        self.db.get_catalog_delta_since_with_options(
            since,
            server_node_id,
            server_node_name,
            include_all_references,
        )
    }
}

fn normalize_sync_asset_kind(raw: Option<&str>) -> Option<&'static str> {
    let clean = raw?.trim().to_ascii_lowercase();
    match clean.as_str() {
        "model" => Some("model"),
        "part" => Some("part"),
        "assembly" => Some("assembly"),
        "outfit" => Some("outfit"),
        "scene" => Some("scene"),
        "media" => Some("media"),
        "reference" => Some("reference"),
        "audio" => Some("audio"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write_test_file(dir: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn cas_skips_zstd_for_png_and_compresses_compressible_pmx() {
        let tmp = TempDir::new().unwrap();
        let cas = CasStore::new(tmp.path().join("vault")).unwrap();
        let src_dir = tmp.path().join("src");

        // Highly compressible PMX-like binary payload
        let pmx_data = vec![0x42u8; 64 * 1024];
        let pmx_path = write_test_file(&src_dir, "model.pmx", &pmx_data);
        let pmx_blob = cas.put_file(&pmx_path).unwrap();
        assert_eq!(pmx_blob.compression, CompressionKind::Zstd);
        assert!(pmx_blob.stored_size < pmx_blob.raw_size);
        assert!(!pmx_blob.deduplicated);

        // PNG extension must skip zstd and store raw
        let png_data = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        let png_path = write_test_file(&src_dir, "tex/body.png", &png_data);
        let png_blob = cas.put_file(&png_path).unwrap();
        assert_eq!(png_blob.compression, CompressionKind::None);
        assert_eq!(png_blob.stored_size, png_blob.raw_size);

        // Re-storing identical PNG must deduplicate
        let png_blob2 = cas.put_file(&png_path).unwrap();
        assert!(png_blob2.deduplicated);
        assert_eq!(png_blob2.blake3_hash, png_blob.blake3_hash);

        // Round-trip read matches byte-for-byte
        assert_eq!(
            cas.read_blob_bytes(&pmx_blob.blake3_hash, Some(CompressionKind::Zstd))
                .unwrap(),
            pmx_data
        );
        assert_eq!(
            cas.read_blob_bytes(&png_blob.blake3_hash, Some(CompressionKind::None))
                .unwrap(),
            png_data
        );
    }

    #[test]
    fn dedup_across_pmx_updates_stores_shared_textures_once() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work_dir = tmp.path().join("models").join("安克雷奇_睡衣");

        // Shared textures (100 KB each) + PMX v1
        let tex_body: Vec<u8> = (0..(100 * 1024)).map(|i| ((i * 31) % 251) as u8).collect();
        let tex_hair: Vec<u8> = (0..(80 * 1024)).map(|i| ((i * 17 + 7) % 251) as u8).collect();
        let pmx_v1 = vec![b'A'; 50 * 1024];

        write_test_file(&work_dir, "tex/body.png", &tex_body);
        write_test_file(&work_dir, "tex/hair.png", &tex_hair);
        write_test_file(&work_dir, "anchorage.pmx", &pmx_v1);

        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("安克雷奇", Some(1), None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "睡衣", None, Some(1)).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "睡衣标准版", &work_dir.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let (v1, v1_files) = engine
            .create_version_from_dir(
                &var.id,
                &work_dir,
                None,
                None,
                "初始版本".to_string(),
                false,
                Some(PmxQuickStats {
                    vertex_count: 85000,
                    material_count: 18,
                    bone_count: 210,
                    morph_count: 42,
                    rigid_body_count: 140,
                    joint_count: 120,
                    texture_count: 2,
                }),
            )
            .unwrap();
        assert_eq!(v1.version_label, "v1.0");
        assert_eq!(v1.branch_name, "main");
        assert_eq!(v1_files.len(), 3);

        // Update ONLY anchorage.pmx while textures stay identical
        let mut pmx_v2 = vec![b'B'; 50 * 1024];
        pmx_v2[0..4].copy_from_slice(b"PMX ");
        write_test_file(&work_dir, "anchorage.pmx", &pmx_v2);

        let (v2, v2_files) = engine
            .create_version_from_dir(
                &var.id,
                &work_dir,
                None,
                None,
                "腰部物理优化".to_string(),
                true,
                None,
            )
            .unwrap();
        assert_eq!(v2.version_label, "v1.1");
        assert_eq!(v2.parent_version_id.as_deref(), Some(v1.id.as_str()));
        assert!(v2.is_release);

        // Shared textures in v2 must incur 0 incremental stored bytes
        for f in &v2_files {
            if f.role == FileRole::Texture {
                assert_eq!(f.stored_size, 0, "Texture {} should be deduplicated", f.rel_path);
            }
        }
        // Only 4 unique blobs total (2 textures + 2 PMX versions), NOT 6!
        let stats = engine.get_vault_stats().unwrap();
        assert_eq!(stats.total_blobs, 4);
        assert!(stats.saved_bytes >= (tex_body.len() + tex_hair.len()) as u64);
        assert!(stats.dedup_ratio > 0.45);

        // Third snapshot with zero changes stores 0 extra bytes
        let (v3, _) = engine
            .create_version_from_dir(&var.id, &work_dir, None, None, "无变更快照".to_string(), false, None)
            .unwrap();
        assert_eq!(v3.version_label, "v1.2");
        assert_eq!(v3.total_stored_size, 0);

        // Diff v1 -> v2 reports 1 modified PMX and 2 unchanged textures
        let diff = engine.diff_versions(&v1.id, &v2.id).unwrap();
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert_eq!(diff.modified.len(), 1);
        assert_eq!(diff.modified[0].rel_path, "anchorage.pmx");
        assert_eq!(diff.unchanged_count, 2);
    }

    #[test]
    fn branching_release_toggle_and_safe_restore_with_recovery() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");

        write_test_file(&work_dir, "model.pmx", b"VERSION_1_DATA");
        write_test_file(&work_dir, "tex/a.png", b"PNG_A");

        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("纳西莫夫", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "赛车服", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "赛车服精修", &work_dir.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let (v1, _) = engine
            .create_version_from_dir(&var.id, &work_dir, None, None, "基础版本".to_string(), false, None)
            .unwrap();

        // Create an experimental branch from v1
        write_test_file(&work_dir, "model.pmx", b"PHYSICS_EXP_DATA");
        let (exp_v1, _) = engine
            .create_version_from_dir(
                &var.id,
                &work_dir,
                Some("physics-exp".to_string()),
                None,
                "五圈下摆实验".to_string(),
                false,
                None,
            )
            .unwrap();
        assert_eq!(exp_v1.branch_name, "physics-exp");
        assert_eq!(exp_v1.version_label, "v1.0");
        assert_eq!(exp_v1.parent_version_id.as_deref(), Some(v1.id.as_str()));

        // Toggle formal release on v1
        let updated = engine.set_version_release(&v1.id, true).unwrap();
        assert!(updated.is_release);

        // Simulate unsaved local edits in work_dir before restoring v1
        write_test_file(&work_dir, "model.pmx", b"UNSAVED_IMPORTANT_EDIT");

        // Safe restore to v1 MUST first create a safety-backup snapshot of UNSAVED_IMPORTANT_EDIT!
        let report = engine
            .restore_version(
                &v1.id,
                RestoreOptions {
                    target_dir: None,
                    create_safety_backup: true,
                    backup_message: None,
                },
            )
            .unwrap();
        assert_eq!(report.restored_files, 2);
        assert!(report.safety_backup_version_id.is_some());

        // Working file is now restored to VERSION_1_DATA
        assert_eq!(fs::read(work_dir.join("model.pmx")).unwrap(), b"VERSION_1_DATA");

        // Recover the unsaved edit from the automatic safety-backup snapshot!
        let backup_id = report.safety_backup_version_id.unwrap();
        let backup_ver = engine.db().get_version(&backup_id).unwrap();
        assert_eq!(backup_ver.branch_name, SAFETY_BACKUP_BRANCH);
        assert_eq!(backup_ver.version_label, "backup-1");

        let recovery_dir = tmp.path().join("recovered");
        let rec_report = engine
            .restore_version(
                &backup_id,
                RestoreOptions {
                    target_dir: Some(recovery_dir.to_string_lossy().to_string()),
                    create_safety_backup: false,
                    backup_message: None,
                },
            )
            .unwrap();
        assert_eq!(rec_report.restored_files, 2);
        assert_eq!(
            fs::read(recovery_dir.join("model.pmx")).unwrap(),
            b"UNSAVED_IMPORTANT_EDIT"
        );
    }

    #[test]
    fn verify_vault_detects_corruption_and_gc_reclaims_unreferenced_blobs() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");

        write_test_file(&work_dir, "char.blend", &vec![0x33u8; 4096]);
        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("TestChar", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "Base", &work_dir.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let (v1, files) = engine
            .create_version_from_dir(&var.id, &work_dir, None, None, "v1".to_string(), false, None)
            .unwrap();

        // Healthy vault passes verification
        let ok_report = engine.verify_vault().unwrap();
        assert!(ok_report.ok);
        assert_eq!(ok_report.checked_blobs, 1);
        assert_eq!(ok_report.valid_blobs, 1);
        assert_eq!(ok_report.total_bytes_verified, 4096);

        // Corrupt the blob file on disk
        let blob = engine.db().get_blob(&files[0].blake3_hash).unwrap().unwrap();
        let blob_path = engine.cas().blob_path(&blob.blake3_hash, blob.compression).unwrap();
        fs::write(&blob_path, b"CORRUPTED_BYTES").unwrap();

        let bad_report = engine.verify_vault().unwrap();
        assert!(!bad_report.ok);
        assert_eq!(bad_report.corrupted_blobs.len(), 1);
        assert_eq!(bad_report.corrupted_blobs[0].blake3_hash, blob.blake3_hash);

        // Delete the version and run GC -> removes unreferenced blob
        engine.db().delete_version(&v1.id).unwrap();
        let gc = engine.garbage_collect().unwrap();
        assert_eq!(gc.removed_blobs, 1);
        assert!(!blob_path.exists());
        assert_eq!(engine.get_vault_stats().unwrap().total_blobs, 0);
    }

    #[test]
    fn settings_and_test_runs_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();

        let settings = AppSettings {
            workspace_root: r"F:\blender".to_string(),
            vault_root: r"\\NAS\3d-models\vault".to_string(),
            blender_path: r"C:\Program Files\Blender\blender.exe".to_string(),
            pmx_editor_path: r"E:\PmxEditor\PmxEditor_x64.exe".to_string(),
            md_path: String::new(),
            python_path: "python".to_string(),
            auto_safety_backup: true,
            auto_generate_thumbnails: true,
            remote_vault_url: "http://192.168.1.100:17420".to_string(),
            remote_api_token: "secret-nas-token".to_string(),
            auto_push_to_nas: true,
            extra: Default::default(),
        };
        engine.db().save_app_settings(&settings).unwrap();
        let loaded = engine.db().load_app_settings(&AppSettings::default()).unwrap();
        assert_eq!(loaded.vault_root, r"\\NAS\3d-models\vault");
        assert_eq!(loaded.workspace_root, r"F:\blender");
        assert_eq!(loaded.remote_vault_url, "http://192.168.1.100:17420");
        assert_eq!(loaded.remote_api_token, "secret-nas-token");
        assert!(loaded.auto_push_to_nas);

        // Verify SMB UNC path auto-selects DELETE journal mode while local path selects WAL
        assert_eq!(
            resolve_sqlite_journal_mode(Some(Path::new(r"\\NAS\models\vault\vault.db"))),
            "DELETE"
        );
        assert_eq!(
            resolve_sqlite_journal_mode(Some(Path::new(r"F:\blender\model-manager\.vault\vault.db"))),
            "WAL"
        );

        let ch = engine.db().upsert_character("C1", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "S1", None, None).unwrap();
        let work = tmp.path().join("w");
        write_test_file(&work, "a.pmx", b"abc");
        let var = engine
            .db()
            .upsert_variant(&sk.id, "V1", &work.to_string_lossy(), None, None, None, None, None)
            .unwrap();
        let (v1, _) = engine
            .create_version_from_dir(&var.id, &work, None, None, "init".to_string(), false, None)
            .unwrap();

        let tr = engine
            .db()
            .insert_test_run(
                &v1.id,
                "pmx-physics",
                "passed",
                "无穿插，刚体正常",
                Some(&serde_json::json!({ "penetratingFrames": 0, "maxVel": 1.2 })),
                None,
            )
            .unwrap();
        let runs = engine.db().list_test_runs(&v1.id).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].id, tr.id);
    }

    #[test]
    fn path_traversal_is_rejected() {
        assert!(normalize_rel_path("../secret.txt").is_err());
        assert!(normalize_rel_path("tex/../../evil.pmx").is_err());
        assert!(normalize_rel_path("/etc/passwd").is_err());
        assert_eq!(normalize_rel_path(r"tex\sub\body.png").unwrap(), "tex/sub/body.png");
    }

    #[test]
    fn m1_explicit_refs_zero_byte_branch_head_moved_409_and_two_parent_merge() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");

        let p_pmx = write_test_file(&work_dir, "model.pmx", b"PMX_A_BASE");
        let p_tex = write_test_file(&work_dir, "tex/body.png", b"\x89PNG\r\n\x1a\nBODY_A");
        let p_note = write_test_file(&work_dir, "readme.txt", b"NOTE_A");

        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("安克雷奇", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "睡衣", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "偏肩长上衣", &work_dir.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let make_files = || {
            vec![
                SnapshotFileInput {
                    rel_path: "model.pmx".into(),
                    abs_source_path: p_pmx.to_string_lossy().into(),
                    role: FileRole::Pmx,
                },
                SnapshotFileInput {
                    rel_path: "tex/body.png".into(),
                    abs_source_path: p_tex.to_string_lossy().into(),
                    role: FileRole::Texture,
                },
                SnapshotFileInput {
                    rel_path: "readme.txt".into(),
                    abs_source_path: p_note.to_string_lossy().into(),
                    role: FileRole::Other,
                },
            ]
        };

        // Commit A on main (empty expectedHeadId = "")
        let res_a = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: var.id.clone(),
                branch_name: "main".into(),
                expected_head_id: Some(String::new()),
                idempotency_key: Some("commit-a-key".into()),
                version_label: Some("v2.0".into()),
                message: "A 初版".into(),
                is_release: true,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: make_files(),
            })
            .unwrap();
        assert!(!res_a.idempotent_replay);
        let commit_a = res_a.commit.id.clone();

        // Duplicate idempotencyKey returns identical commit without creating a new one!
        let replay = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: var.id.clone(),
                branch_name: "main".into(),
                expected_head_id: Some(String::new()),
                idempotency_key: Some("commit-a-key".into()),
                version_label: Some("v2.0".into()),
                message: "A 初版".into(),
                is_release: true,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: make_files(),
            })
            .unwrap();
        assert!(replay.idempotent_replay);
        assert_eq!(replay.commit.id, commit_a);

        // Commit B on main (modify readme.txt)
        fs::write(&p_note, b"NOTE_B_MAIN").unwrap();
        let res_b = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: var.id.clone(),
                branch_name: "main".into(),
                expected_head_id: Some(commit_a.clone()),
                idempotency_key: None,
                version_label: Some("v2.1".into()),
                message: "B 主线更新说明".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: make_files(),
            })
            .unwrap();
        let commit_b = res_b.commit.id.clone();
        assert_eq!(res_b.commit.parents, vec![commit_a.clone()]);

        // Stale expectedHeadId (= A, while main is at B) MUST fail with HeadMoved!
        let stale_err = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: var.id.clone(),
                branch_name: "main".into(),
                expected_head_id: Some(commit_a.clone()),
                idempotency_key: None,
                version_label: None,
                message: "stale".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: make_files(),
            })
            .unwrap_err();
        match stale_err {
            VaultError::HeadMoved {
                expected_head_id,
                actual_head_id,
            } => {
                assert_eq!(expected_head_id.as_deref(), Some(commit_a.as_str()));
                assert_eq!(actual_head_id.as_deref(), Some(commit_b.as_str()));
            }
            other => panic!("Expected HeadMoved, got {other:?}"),
        }

        // Create branch `实验/发片优化` + protected tag `release-2.0` from historical commit A -> 0 bytes added!
        let stats_before = engine.get_vault_stats().unwrap();
        let exp_ref = engine
            .create_ref(&var.id, RefKind::Branch, "实验/发片优化", &commit_a, false)
            .unwrap();
        assert_eq!(exp_ref.target_version_id, commit_a);
        let tag_ref = engine
            .create_ref(&var.id, RefKind::Tag, "release-2.0", &commit_a, true)
            .unwrap();
        assert!(tag_ref.is_protected);
        let stats_after = engine.get_vault_stats().unwrap();
        assert_eq!(stats_before.total_stored_bytes, stats_after.total_stored_bytes);
        assert_eq!(stats_before.total_blobs, stats_after.total_blobs);

        // Commit D on `实验/发片优化` (modifies model.pmx only; readme stays NOTE_A) -> parent MUST be A (not B)!
        fs::write(&p_pmx, b"PMX_D_EXP_HAIR").unwrap();
        fs::write(&p_note, b"NOTE_A").unwrap();
        let res_d = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: var.id.clone(),
                branch_name: "实验/发片优化".into(),
                expected_head_id: Some(commit_a.clone()),
                idempotency_key: None,
                version_label: Some("v2.0-exp1".into()),
                message: "D 实验发片".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: make_files(),
            })
            .unwrap();
        let commit_d = res_d.commit.id.clone();
        assert_eq!(res_d.commit.parents, vec![commit_a.clone()]);

        // Verify main STILL points to B!
        let graph = engine.get_asset_graph(&var.id).unwrap();
        let main_ref = graph
            .refs
            .iter()
            .find(|r| r.kind == RefKind::Branch && r.name == "main")
            .unwrap();
        assert_eq!(main_ref.target_version_id, commit_b);

        // 3-Way Merge preview (`实验/发片优化` -> `main`): LCA is A, B changed readme.txt, D changed model.pmx -> clean auto-merge!
        let preview = engine.preview_merge(&var.id, "实验/发片优化", "main").unwrap();
        assert_eq!(preview.base_commit_id.as_deref(), Some(commit_a.as_str()));
        assert!(preview.can_auto_merge);
        assert!(preview.conflicts.is_empty());

        let merged = engine
            .commit_merge(MergeCommitInput {
                asset_id: var.id.clone(),
                source_ref_or_commit: "实验/发片优化".into(),
                target_branch: "main".into(),
                expected_target_head_id: Some(commit_b.clone()),
                resolutions: Default::default(),
                message: Some("合并实验发片到主线".into()),
                version_label: Some("v2.2".into()),
                is_release: true,
            })
            .unwrap();
        assert_eq!(merged.commit.parents, vec![commit_b.clone(), commit_d.clone()]);
        assert_eq!(merged.merged_file_count, 3);

        // Deleting experimental branch removes ONLY the pointer; commit D and protected tag remain intact!
        engine
            .delete_ref(&var.id, RefKind::Branch, "实验/发片优化")
            .unwrap();
        assert!(engine.db().get_version(&commit_d).is_ok());
        // Deleting protected tag MUST fail!
        assert!(matches!(
            engine.delete_ref(&var.id, RefKind::Tag, "release-2.0"),
            Err(VaultError::ProtectedRef(_))
        ));

        // Unified archived file reader supports offline byte-range reads even after deleting work_dir!
        fs::remove_dir_all(&work_dir).unwrap();
        let manifest_d = engine.get_commit_manifest(&commit_d).unwrap();
        assert!(manifest_d.all_available_in_vault);
        let pmx_entry = manifest_d
            .files
            .iter()
            .find(|f| f.rel_path == "model.pmx")
            .unwrap();
        let handle = engine.open_archived_file(&pmx_entry.blake3_hash).unwrap();
        assert_eq!(handle.read_all().unwrap(), b"PMX_D_EXP_HAIR");
        assert_eq!(handle.read_range(4, 8).unwrap(), b"D_EXP");
    }

    #[test]
    fn m3_chunked_zstd_frames_fastcdc_range_boundaries_and_cross_char_gc() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let work_a = tmp.path().join("char_a");
        let work_b = tmp.path().join("char_b");
        fs::create_dir_all(&work_a).unwrap();
        fs::create_dir_all(&work_b).unwrap();

        // Build a 3-frame Zstd .blend (RFC 8878 exact multi-frame!)
        let mut blend_bytes = Vec::new();
        for frame_idx in 0..3u8 {
            let mut raw = vec![frame_idx.wrapping_mul(37).wrapping_add(11); 64 * 1024];
            for (i, b) in raw.iter_mut().enumerate() {
                *b ^= (i % 199) as u8;
            }
            blend_bytes.extend_from_slice(&zstd::bulk::compress(&raw, 3).unwrap());
        }
        // Build a >1.4 MiB pseudo-random compressible .pmx so FastCDC splits into >=2 chunks!
        let mut pmx_bytes = Vec::with_capacity(1_500_000);
        let mut state: u64 = 0x1234_5678_9abc_def0;
        for i in 0..1_500_000usize {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            pmx_bytes.push(((state >> 56) as u8) & 0x3F ^ ((i % 29) as u8));
        }

        // Shared identical files across Character A and Character B (different paths/names!)
        let shared_tex = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 42, 99, 128, 255];
        let shared_vmd = b"Vocaloid Motion Data 0002\0\0\0\0\0SharedMotionPayloadBytes1234567890".to_vec();
        let shared_wav = b"RIFF\x24\x00\x00\x00WAVEfmt shared audio payload".to_vec();

        fs::write(work_a.join("model_a.blend"), &blend_bytes).unwrap();
        fs::write(work_a.join("model_a.pmx"), &pmx_bytes).unwrap();
        fs::write(work_a.join("tex_face.png"), &shared_tex).unwrap();
        fs::write(work_a.join("dance_a.vmd"), &shared_vmd).unwrap();
        fs::write(work_a.join("bgm_a.wav"), &shared_wav).unwrap();

        fs::write(work_b.join("shared_skin.png"), &shared_tex).unwrap();
        fs::write(work_b.join("dance_b.vmd"), &shared_vmd).unwrap();
        fs::write(work_b.join("bgm_b.wav"), &shared_wav).unwrap();

        let engine = VaultEngine::open(&vault_root).unwrap();

        let ca = engine.db().upsert_character("安克雷奇", None, None, None).unwrap();
        let sa = engine.db().upsert_skin(&ca.id, "睡衣", None, None).unwrap();
        let va = engine
            .db()
            .upsert_variant(&sa.id, "长上衣", &work_a.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let cb = engine.db().upsert_character("纳西莫夫", None, None, None).unwrap();
        let sb = engine.db().upsert_skin(&cb.id, "睡衣", None, None).unwrap();
        let vb = engine
            .db()
            .upsert_variant(&sb.id, "纳西莫夫睡衣", &work_b.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let files_a = collect_directory_files(&work_a).unwrap();
        let commit_a = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: va.id.clone(),
                branch_name: "exp-char-a".into(),
                expected_head_id: Some(String::new()),
                idempotency_key: Some("m3-char-a".into()),
                version_label: Some("v1.0".into()),
                message: "Char A initial chunked".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: files_a,
            })
            .unwrap();

        // Verify .blend and >1.4 MiB .pmx were stored with Chunked layout and multi-chunk boundary Range reads!
        let vf_a = engine.db().list_version_files(&commit_a.commit.id).unwrap();
        let blend_vf = vf_a.iter().find(|f| f.rel_path == "model_a.blend").unwrap();
        let pmx_vf = vf_a.iter().find(|f| f.rel_path == "model_a.pmx").unwrap();
        assert_eq!(
            engine.db().get_file_layout(&blend_vf.blake3_hash).unwrap().unwrap().layout_kind,
            LayoutKind::Chunked
        );
        assert_eq!(
            engine.db().get_file_layout(&pmx_vf.blake3_hash).unwrap().unwrap().layout_kind,
            LayoutKind::Chunked
        );
        let pmx_chunks = engine.db().list_file_chunks(&pmx_vf.blake3_hash).unwrap();
        assert!(pmx_chunks.len() >= 2, "Expected >=2 FastCDC chunks, got {}", pmx_chunks.len());

        // Cross-chunk-boundary read_range verification + streaming reader full BLAKE3 check!
        let boundary = pmx_chunks[0].raw_size;
        let pmx_handle = engine.open_archived_file(&pmx_vf.blake3_hash).unwrap();
        let cross_slice = pmx_handle.read_range(boundary - 128, boundary + 255).unwrap();
        assert_eq!(
            cross_slice.as_slice(),
            &pmx_bytes[(boundary as usize - 128)..=(boundary as usize + 255)]
        );
        let mut streamed = Vec::new();
        std::io::Read::read_to_end(&mut pmx_handle.open_stream_reader().unwrap(), &mut streamed)
            .unwrap();
        assert_eq!(streamed, pmx_bytes);

        let blend_handle = engine.open_archived_file(&blend_vf.blake3_hash).unwrap();
        assert_eq!(blend_handle.read_all().unwrap(), blend_bytes);

        // Commit Character B with identical texture + VMD + WAV at DIFFERENT paths -> 0 extra stored bytes!
        let files_b = collect_directory_files(&work_b).unwrap();
        let commit_b = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: vb.id.clone(),
                branch_name: "main".into(),
                expected_head_id: Some(String::new()),
                idempotency_key: Some("m3-char-b".into()),
                version_label: Some("v1.0".into()),
                message: "Char B shared assets".into(),
                is_release: true,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: files_b,
            })
            .unwrap();
        assert_eq!(
            commit_b.commit.total_stored_size, 0,
            "Second character with identical files must add 0 stored bytes"
        );

        let stats = engine.storage_stats_v2().unwrap();
        assert!(stats.cross_character_saved_bytes > 0);
        assert!(stats.chunked_files >= 2);
        assert!(stats.unique_chunks >= 4);

        // Delete Character A's unprotected experimental branch ref and run Root-Tracing GC (dry-run then real) ->
        // Char A's exclusive chunks are reclaimed, while Char B's shared files stay 100% intact!
        engine.delete_ref(&va.id, RefKind::Branch, "exp-char-a").unwrap();
        let dry = engine.gc_v2(true).unwrap();
        assert!(dry.candidate_chunks >= 2);
        assert_eq!(dry.removed_chunks, 0);

        let real_gc = engine.gc_v2(false).unwrap();
        assert!(real_gc.removed_chunks >= 2);
        assert!(real_gc.reclaimed_bytes > 0);

        // Verify Character B's full archive is STILL 100% intact and passes verify_vault!
        let vf_b = engine.db().list_version_files(&commit_b.commit.id).unwrap();
        assert_eq!(vf_b.len(), 3);
        for f in &vf_b {
            let data = engine.read_blob(&f.blake3_hash).unwrap();
            assert!(!data.is_empty());
        }
        let verify = engine.verify_vault().unwrap();
        assert!(verify.ok, "Vault verify failed after GC: {:?}", verify);
    }

    #[test]
    fn m2w_bind_vs_fetch_partial_commit_shelf_revert_and_release_guards() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let seed_dir = tmp.path().join("seed");
        let existing_dir = tmp.path().join("existing_orig");
        let managed_dir = tmp.path().join("ssd_managed");
        fs::create_dir_all(seed_dir.join("tex")).unwrap();
        fs::create_dir_all(&existing_dir).unwrap();

        fs::write(seed_dir.join("model.blend"), b"BLEND_V1_ORIGINAL").unwrap();
        fs::write(seed_dir.join("model.pmx"), b"PMX_V1_ORIGINAL").unwrap();
        fs::write(seed_dir.join("tex/body.png"), b"\x89PNG\r\n\x1a\nTEX_V1").unwrap();
        fs::write(existing_dir.join("model.pmx"), b"PMX_V1_ORIGINAL").unwrap();

        let engine = VaultEngine::open(&vault_root).unwrap();
        let ch = engine.db().upsert_character("安克雷奇", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "睡衣", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "偏肩长上衣", &seed_dir.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let base_commit = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: var.id.clone(),
                branch_name: "main".into(),
                expected_head_id: Some(String::new()),
                idempotency_key: Some("ws-base".into()),
                version_label: Some("v1.0".into()),
                message: "Baseline B".into(),
                is_release: true,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&seed_dir).unwrap(),
            })
            .unwrap();

        let base_blend_hash = engine
            .db()
            .list_version_files(&base_commit.commit.id)
            .unwrap()
            .into_iter()
            .find(|f| f.rel_path == "model.blend")
            .unwrap()
            .blake3_hash;

        let offline_ctx = RemoteVerificationContext::default();

        // 1. Bind existing directory (`managed=false`) -> overlap rejected, Release ALWAYS blocked!
        let (ws1, bound_copy, _st1) = engine
            .bind_or_fetch_working_copy(
                BindOrFetchInput {
                    workspace_id: None,
                    workspace_name: Some("原目录只读绑定".into()),
                    workspace_root: None,
                    asset_id: var.id.clone(),
                    branch_name: Some("main".into()),
                    commit_id: Some(base_commit.commit.id.clone()),
                    local_dir: existing_dir.to_string_lossy().into(),
                    mode: "bind".into(),
                    include_paths: None,
                    scope: None,
                },
                &offline_ctx,
            )
            .unwrap();
        assert!(!bound_copy.managed);

        // Overlapping nested path MUST be rejected!
        assert!(matches!(
            engine.bind_or_fetch_working_copy(
                BindOrFetchInput {
                    workspace_id: None,
                    workspace_name: None,
                    workspace_root: None,
                    asset_id: var.id.clone(),
                    branch_name: Some("main".into()),
                    commit_id: Some(base_commit.commit.id.clone()),
                    local_dir: existing_dir.join("nested").to_string_lossy().into(),
                    mode: "fetch".into(),
                    include_paths: None,
                    scope: None,
                },
                &offline_ctx,
            ),
            Err(VaultError::WorkspaceOverlap(_))
        ));

        let verified_nas_ctx = RemoteVerificationContext {
            remote_configured: true,
            remote_reachable: true,
            remote_head_id: Some(base_commit.commit.id.clone()),
            nas_base_commit_verified: true,
            nas_verify_error: None,
        };
        let bound_rel_plan = engine
            .build_workspace_action_plan(
                &bound_copy.id,
                PlanWorkspaceActionInput {
                    action: "release".into(),
                    target_branch: None,
                    target_commit_id: None,
                    selected_paths: None,
                    include_paths: None,
                    scope: None,
                },
                &verified_nas_ctx,
            )
            .unwrap();
        assert!(!bound_rel_plan.can_execute, "Unmanaged dir MUST NOT be releasable!");

        // 2. Fetch to managed SSD dir (`managed=true`) attaching explicitly to existing `ws1.id`,
        //    directly edit BL + PMX + texture + add untracked note!
        let (ws2, copy, _st2) = engine
            .bind_or_fetch_working_copy(
                BindOrFetchInput {
                    workspace_id: Some(ws1.id.clone()),
                    workspace_name: Some("SSD 受管区".into()),
                    workspace_root: None,
                    asset_id: var.id.clone(),
                    branch_name: Some("main".into()),
                    commit_id: Some(base_commit.commit.id.clone()),
                    local_dir: managed_dir.to_string_lossy().into(),
                    mode: "fetch".into(),
                    include_paths: None,
                    scope: None,
                },
                &verified_nas_ctx,
            )
            .unwrap();
        assert!(copy.managed);
        assert_eq!(ws2.id, ws1.id, "Explicit workspace_id MUST attach copy to existing workspace!");

        fs::write(managed_dir.join("model.blend"), b"BLEND_EDITED_UNSELECTED").unwrap();
        fs::write(managed_dir.join("model.pmx"), b"PMX_EDITED_SELECTED").unwrap();
        fs::write(managed_dir.join("tex/body.png"), b"\x89PNG\r\n\x1a\nTEX_V2").unwrap();
        fs::write(managed_dir.join("my_notes.txt"), b"untracked note").unwrap();

        // 3. Partial commit selecting ONLY PMX + texture -> new commit STILL carries baseline's BL,
        //    while local BL stays `modified` on disk!
        let partial = engine
            .submit_workspace_changes(
                &copy.id,
                WorkspaceSubmitInput {
                    selected_paths: vec!["model.pmx".into(), "tex/body.png".into()],
                    deleted_paths: vec![],
                    renamed_paths: vec![],
                    branch_name: Some("main".into()),
                    message: "只提交 PMX 与贴图".into(),
                    version_label: Some("v1.1".into()),
                    is_release: false,
                    idempotency_key: Some("partial-submit-1".into()),
                    push_to_nas: false,
                    remote_url: None,
                    api_token: None,
                },
                &offline_ctx,
                |db, cas, p| storage_v2::store_file_default_chunked(db, cas, p),
            )
            .unwrap();

        let partial_files = engine.db().list_version_files(&partial.commit.id).unwrap();
        assert_eq!(partial_files.len(), 3, "Baseline BL must stay in synthesized commit!");
        let committed_bl = partial_files.iter().find(|f| f.rel_path == "model.blend").unwrap();
        assert_eq!(
            committed_bl.blake3_hash, base_blend_hash,
            "Unselected BL MUST keep exact baseline hash, NOT disk edit!"
        );
        assert_eq!(
            fs::read(managed_dir.join("model.blend")).unwrap(),
            b"BLEND_EDITED_UNSELECTED"
        );
        assert!(partial.remaining_modified_count >= 2); // modified BL + untracked my_notes.txt

        // 4. Shelf modified BL (with revert_after_shelf=true), survive GC dry-run, apply back!
        let shelf = engine
            .create_shelf(
                &copy.id,
                CreateShelfInput {
                    name: "暂存未完BL".into(),
                    message: Some("切任务前暂存".into()),
                    selected_paths: Some(vec!["model.blend".into()]),
                    revert_after_shelf: true,
                },
                &offline_ctx,
            )
            .unwrap();
        assert_eq!(
            fs::read(managed_dir.join("model.blend")).unwrap(),
            b"BLEND_V1_ORIGINAL"
        );
        // Apply shelf back & drop shelf -> BL edit restored!
        let _ = engine
            .apply_shelf(&copy.id, &shelf.id, true, &offline_ctx)
            .unwrap();
        assert_eq!(
            fs::read(managed_dir.join("model.blend")).unwrap(),
            b"BLEND_EDITED_UNSELECTED"
        );

        // 5. Selective revert of ONLY model.blend -> preserves untracked my_notes.txt!
        let rev_plan = engine
            .build_workspace_action_plan(
                &copy.id,
                PlanWorkspaceActionInput {
                    action: "revert".into(),
                    target_branch: None,
                    target_commit_id: None,
                    selected_paths: Some(vec!["model.blend".into(), "my_notes.txt".into()]),
                    include_paths: None,
                    scope: None,
                },
                &offline_ctx,
            )
            .unwrap();
        let _ = engine
            .apply_workspace_action_plan(&rev_plan, &offline_ctx)
            .unwrap();
        assert_eq!(
            fs::read(managed_dir.join("model.blend")).unwrap(),
            b"BLEND_V1_ORIGINAL"
        );
        assert!(managed_dir.join("my_notes.txt").is_file(), "Untracked file must NOT be deleted!");

        // 6. Release Space Guards:
        //    a) Unpushed outbox -> BLOCKED!
        let rel_unpushed = engine
            .build_workspace_action_plan(
                &copy.id,
                PlanWorkspaceActionInput {
                    action: "release".into(),
                    target_branch: None,
                    target_commit_id: None,
                    selected_paths: None,
                    include_paths: None,
                    scope: None,
                },
                &verified_nas_ctx,
            )
            .unwrap();
        assert!(!rel_unpushed.can_execute);

        // Confirm outbox entry
        engine
            .db()
            .update_outbox_status(&partial.outbox.id, "confirmed", None, None, false)
            .unwrap();

        //    b) NAS offline -> BLOCKED!
        let rel_offline = engine
            .build_workspace_action_plan(
                &copy.id,
                PlanWorkspaceActionInput {
                    action: "release".into(),
                    target_branch: None,
                    target_commit_id: None,
                    selected_paths: None,
                    include_paths: None,
                    scope: None,
                },
                &offline_ctx,
            )
            .unwrap();
        assert!(!rel_offline.can_execute);

        //    c) NAS verified + clean tracked files -> plan succeeds, but editing file AFTER plan aborts apply!
        let rel_ok_plan = engine
            .build_workspace_action_plan(
                &copy.id,
                PlanWorkspaceActionInput {
                    action: "release".into(),
                    target_branch: None,
                    target_commit_id: None,
                    selected_paths: None,
                    include_paths: None,
                    scope: None,
                },
                &verified_nas_ctx,
            )
            .unwrap();
        assert!(rel_ok_plan.can_execute);
        assert_eq!(rel_ok_plan.items.len(), 3); // 3 tracked files (my_notes.txt skipped!)
        assert_eq!(rel_ok_plan.skipped.len(), 1);

        // Mutate file after preflight -> apply MUST abort!
        fs::write(managed_dir.join("model.pmx"), b"SAVED_AFTER_PREFLIGHT").unwrap();
        assert!(matches!(
            engine.apply_workspace_action_plan(&rel_ok_plan, &verified_nas_ctx),
            Err(VaultError::ReleaseBlocked { .. })
        ));
        // Restore clean PMX, re-plan & release -> frees exact bytes, marks `released`, preserves untracked!
        fs::write(managed_dir.join("model.pmx"), b"PMX_EDITED_SELECTED").unwrap();
        let rel_final = engine
            .build_workspace_action_plan(
                &copy.id,
                PlanWorkspaceActionInput {
                    action: "release".into(),
                    target_branch: None,
                    target_commit_id: None,
                    selected_paths: None,
                    include_paths: None,
                    scope: None,
                },
                &verified_nas_ctx,
            )
            .unwrap();
        let freed = engine
            .apply_workspace_action_plan(&rel_final, &verified_nas_ctx)
            .unwrap();
        assert!(freed.net_bytes_freed > 0);
        assert_eq!(freed.applied_files, 3);
        assert!(!managed_dir.join("model.pmx").exists());
        assert!(managed_dir.join("my_notes.txt").is_file());

        // Re-fetch after release -> restores 100% exact bytes!
        let refetch_plan = engine
            .build_workspace_action_plan(
                &copy.id,
                PlanWorkspaceActionInput {
                    action: "fetch".into(),
                    target_branch: Some("main".into()),
                    target_commit_id: Some(partial.commit.id.clone()),
                    selected_paths: None,
                    include_paths: None,
                    scope: None,
                },
                &verified_nas_ctx,
            )
            .unwrap();
        let _ = engine
            .apply_workspace_action_plan(&refetch_plan, &verified_nas_ctx)
            .unwrap();
        assert_eq!(
            fs::read(managed_dir.join("model.pmx")).unwrap(),
            b"PMX_EDITED_SELECTED"
        );
        assert_eq!(
            fs::read(managed_dir.join("model.blend")).unwrap(),
            b"BLEND_V1_ORIGINAL"
        );
    }

    #[test]
    fn wave3_parts_bindings_preservation_standalone_assets_and_gc_roots() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work_dir = tmp.path().join("models").join("纳西莫夫_睡衣");
        write_test_file(&work_dir, "model.pmx", b"PMX_MODEL_V1_BYTES");
        write_test_file(&work_dir, "TEX/body.png", b"SHARED_PNG_BYTES_123456");

        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("纳西莫夫", Some(1), None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "睡衣", None, Some(1)).unwrap();
        let var = engine
            .db()
            .upsert_variant(
                &sk.id,
                "睡衣标准版",
                &work_dir.to_string_lossy(),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();

        let (v1, v1_files) = engine
            .create_version_from_dir(
                &var.id,
                &work_dir,
                None,
                None,
                "v1".to_string(),
                false,
                None,
            )
            .unwrap();
        let pmx_file = v1_files.iter().find(|f| f.role == FileRole::Pmx).unwrap();
        let tex_file = v1_files.iter().find(|f| f.role == FileRole::Texture).unwrap();
        let (asset_id, _) = engine.db().resolve_asset_ids(&var.id).unwrap();

        // 1. Index a part occurrence and apply manual binding override
        let now = chrono::Utc::now().to_rfc3339();
        let occ1 = PartOccurrenceRecord {
            id: uuid::Uuid::new_v4().to_string(),
            asset_id: asset_id.clone(),
            commit_id: v1.id.clone(),
            file_id: pmx_file.id.clone(),
            file_hash: pmx_file.blake3_hash.clone(),
            source_format: "pmx".to_string(),
            name: "DressMat".to_string(),
            slot: "top".to_string(),
            locator_json: serde_json::json!({ "materialNames": ["DressMat"] }).to_string(),
            fingerprint: "fp-dress-mat-001".to_string(),
            vertex_count: 1200,
            face_count: 600,
            materials: vec!["DressMat".to_string()],
            textures: vec!["TEX/body.png".to_string()],
            bones: vec!["上半身".to_string()],
            dependencies: vec!["TEX/body.png".to_string()],
            confidence: 0.72,
            needs_review: true,
            warnings: vec![],
            created_at: now.clone(),
        };
        let (occ_rec_1, preserved_1) = engine
            .db()
            .upsert_part_occurrence_preserving_bindings(&occ1)
            .unwrap();
        assert!(!preserved_1);

        let updated = engine
            .db()
            .update_part_binding(
                &occ_rec_1.id,
                UpdatePartBindingInput {
                    part_asset_id: None,
                    display_name: Some("睡衣上衣（精修）".to_string()),
                    slot: Some("outfit".to_string()),
                    group_key: Some("pajama-set".to_string()),
                    excluded: Some(false),
                    review_state: Some("confirmed".to_string()),
                    compatible_chars: Some(vec!["纳西莫夫".to_string(), "安克雷奇".to_string()]),
                    tags: Some(vec!["手工确认".to_string()]),
                    notes: Some("核心服装部件".to_string()),
                },
            )
            .unwrap();
        assert_eq!(updated.display_name, "睡衣上衣（精修）");
        assert_eq!(updated.slot, "outfit");
        assert_eq!(updated.review_state, "confirmed");

        // 2. Rescan on a new commit v2 -> manual binding MUST be preserved!
        write_test_file(&work_dir, "model.pmx", b"PMX_MODEL_V2_BYTES");
        let (v2, v2_files) = engine
            .create_version_from_dir(&var.id, &work_dir, None, None, "v2".to_string(), false, None)
            .unwrap();
        let pmx_v2 = v2_files.iter().find(|f| f.role == FileRole::Pmx).unwrap();
        let occ2 = PartOccurrenceRecord {
            id: uuid::Uuid::new_v4().to_string(),
            commit_id: v2.id.clone(),
            file_id: pmx_v2.id.clone(),
            file_hash: pmx_v2.blake3_hash.clone(),
            ..occ1.clone()
        };
        let (_occ_rec_2, preserved_2) = engine
            .db()
            .upsert_part_occurrence_preserving_bindings(&occ2)
            .unwrap();
        assert!(preserved_2, "Manual binding must be inherited across rescans!");

        let wardrobe = engine
            .db()
            .list_parts_wardrobe(
                Some("睡衣上衣"),
                Some("outfit"),
                Some("纳西莫夫"),
                Some("pmx"),
                None,
                false,
            )
            .unwrap();
        assert!(!wardrobe.is_empty());
        assert_eq!(wardrobe[0].display_name, "睡衣上衣（精修）");
        assert_eq!(wardrobe[0].review_state, "confirmed");

        // Marking stale locator keys sets `needs_rebind`
        let stale = engine
            .db()
            .mark_stale_part_occurrences_needs_rebind(&v2.id, &pmx_v2.id, &["non-existent-id".to_string()])
            .unwrap();
        assert_eq!(stale, 1);

        // 3. Standalone asset creation (`part`, `outfit`) MUST NOT clutter `get_library_tree()`
        let (part_asset_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "睡衣部件_L2",
                "part://test/pajama",
                "part_extract",
                &["L2".to_string()],
            )
            .unwrap();

        let lib_tree = engine.get_library_tree().unwrap();
        assert_eq!(
            lib_tree.characters.len(),
            1,
            "Standalone _部件库 must be hidden from character sidebar"
        );
        assert_eq!(lib_tree.characters[0].name, "纳西莫夫");

        let all_assets = engine.list_assets().unwrap();
        assert!(all_assets
            .iter()
            .any(|a| a.id == part_asset_id && a.kind == "part"));

        // 4. `create_commit_from_entries` reuses existing texture blob with 0 new blob writes
        let before_blobs = engine.get_vault_stats().unwrap().total_blobs;
        let part_commit = engine
            .create_commit_from_entries(
                &part_asset_id,
                "main",
                &[],
                Some("v1.0"),
                "提取 L2 部件",
                false,
                Some("part_extract"),
                vec![
                    SynthesizedCommitEntry {
                        rel_path: "part.pmx".to_string(),
                        role: FileRole::Pmx,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"EXTRACTED_PART_PMX_BYTES".to_vec(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "TEX/body.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::ExistingHash {
                            blake3_hash: tex_file.blake3_hash.clone(),
                            raw_size: tex_file.raw_size,
                        },
                    },
                ],
            )
            .unwrap();
        let after_blobs = engine.get_vault_stats().unwrap().total_blobs;
        assert_eq!(
            after_blobs,
            before_blobs + 1,
            "Only newly synthesized part.pmx should add a blob; texture must be reused"
        );

        // 5. Create an outfit asset locking `part_commit` via `assembly_slots` and verify GC protects it
        let (outfit_asset_id, _) = engine
            .db()
            .upsert_standalone_asset("outfit", "纳西莫夫睡衣套组", "outfit://test/1", "assembly", &[])
            .unwrap();
        let outfit_commit = engine
            .create_commit_from_entries(
                &outfit_asset_id,
                "main",
                &[],
                Some("v1.0"),
                "保存换装",
                false,
                Some("outfit"),
                vec![SynthesizedCommitEntry {
                    rel_path: "outfit_manifest.json".to_string(),
                    role: FileRole::Other,
                    source: CommitEntrySource::RawBytes {
                        bytes: b"{}".to_vec(),
                    },
                }],
            )
            .unwrap();

        engine
            .db()
            .replace_assembly_slots(
                &outfit_commit.commit.id,
                &[AssemblySlotRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: outfit_commit.commit.id.clone(),
                    slot: "outfit".to_string(),
                    ordinal: 0,
                    target_asset_id: part_asset_id.clone(),
                    target_commit_id: part_commit.commit.id.clone(),
                    parameters: serde_json::json!({}),
                }],
            )
            .unwrap();

        // Also test active job lease protection
        let job = JobRecord {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "assembly_build".to_string(),
            input_hash: "abc".to_string(),
            status: "running".to_string(),
            progress: 0.5,
            stage: "building".to_string(),
            message: "test".to_string(),
            error_code: None,
            error_detail: None,
            result: None,
            artifact_path: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        engine.db().insert_job(&job).unwrap();
        engine
            .db()
            .insert_lease(&LeaseRecord {
                id: uuid::Uuid::new_v4().to_string(),
                job_id: job.id.clone(),
                commit_id: Some(v1.id.clone()),
                file_hash: None,
                expires_at: (chrono::Utc::now() + chrono::Duration::minutes(30)).to_rfc3339(),
                created_at: now.clone(),
            })
            .unwrap();

        let gc_res = engine.gc_v2(false).unwrap();
        assert_eq!(
            gc_res.removed_blobs, 0,
            "Active lease + assembly_slots must protect referenced commits from GC"
        );
        assert!(engine.read_blob(&pmx_file.blake3_hash).is_ok());

        // 6. Custom Library Groups (#108): nested categories, cycle prevention, multi-category & custom kind, safe delete
        let root_cat = engine
            .db()
            .create_category(CreateCategoryInput {
                name: "碧蓝航线".to_string(),
                parent_id: None,
                kind: Some("custom".to_string()),
                color: Some("#38bdf8".to_string()),
                icon: Some("folder".to_string()),
                sort_order: Some(1),
            })
            .unwrap();
        let child_cat = engine
            .db()
            .create_category(CreateCategoryInput {
                name: "睡衣系列".to_string(),
                parent_id: Some(root_cat.id.clone()),
                kind: Some("outfit".to_string()),
                color: Some("#f472b6".to_string()),
                icon: Some("tag".to_string()),
                sort_order: Some(2),
            })
            .unwrap();
        // Cycle guard: root_cat cannot become child of child_cat
        assert!(engine
            .db()
            .update_category(
                &root_cat.id,
                UpdateCategoryInput {
                    parent_id: Some(Some(child_cat.id.clone())),
                    ..Default::default()
                }
            )
            .is_err());

        // Assign asset to BOTH categories and change custom kind
        let updated_asset = engine
            .db()
            .set_asset_categories(
                &asset_id,
                &[root_cat.id.clone(), child_cat.id.clone()],
                Some("睡衣定制"),
            )
            .unwrap();
        assert_eq!(updated_asset.id, asset_id);
        assert_eq!(updated_asset.kind, "睡衣定制");
        assert_eq!(updated_asset.category_ids.len(), 2);

        // Delete root_cat -> child_cat is reparented to None (root), asset & its versions stay 100% intact!
        engine.db().delete_category(&root_cat.id).unwrap();
        let cat_list = engine.db().list_categories_with_memberships().unwrap();
        assert_eq!(cat_list.categories.len(), 1);
        assert_eq!(cat_list.categories[0].id, child_cat.id);
        assert_eq!(cat_list.categories[0].parent_id, None);
        assert_eq!(cat_list.categories[0].asset_count, 1);

        let asset_after = engine.get_asset(&asset_id).unwrap();
        assert_eq!(asset_after.category_ids, vec![child_cat.id.clone()]);
        assert_eq!(asset_after.version_count, 2);
    }

    #[test]
    fn reference_meta_skin_name_migration_from_legacy_db() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let db_path = vault_root.join("vault.db");

        // Open once to seed schema, then recreate legacy `reference_meta` WITHOUT `skin_name`
        // to simulate upgrading an existing database from before #233.
        let legacy_asset_id = {
            let engine = VaultEngine::open(&vault_root).unwrap();
            let (aid, _) = engine
                .db()
                .create_reference_asset(
                    "旧库三视图",
                    "references/legacy",
                    "reference",
                    &["三视图".to_string()],
                    Some("turnaround"),
                    "安克雷奇",
                    "",
                    "旧库备注",
                )
                .unwrap();
            let conn = engine.db().connection();
            conn.execute_batch(
                "DROP INDEX IF EXISTS idx_reference_meta_char_skin;
                 CREATE TABLE reference_meta_old (
                     asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
                     ref_type TEXT NOT NULL DEFAULT 'concept',
                     character_name TEXT NOT NULL DEFAULT '',
                     notes TEXT NOT NULL DEFAULT '',
                     updated_at TEXT NOT NULL
                 );
                 INSERT INTO reference_meta_old (asset_id, ref_type, character_name, notes, updated_at)
                 SELECT asset_id, ref_type, character_name, notes, updated_at FROM reference_meta;
                 DROP TABLE reference_meta;
                 ALTER TABLE reference_meta_old RENAME TO reference_meta;",
            )
            .unwrap();
            aid
        };

        assert!(db_path.is_file());
        // Re-opening must run PRAGMA table_info + ALTER TABLE ADD COLUMN skin_name cleanly
        let engine = VaultEngine::open(&vault_root).unwrap();
        let meta = engine
            .db()
            .get_reference_meta(&legacy_asset_id)
            .unwrap()
            .expect("legacy reference_meta row must survive migration");
        assert_eq!(meta.character_name, "安克雷奇");
        assert_eq!(meta.skin_name, "");
        assert_eq!(meta.notes, "旧库备注");

        // Updating skin_name persists cleanly and surfaces on get_asset_record
        engine
            .db()
            .update_reference_asset(
                &legacy_asset_id,
                None,
                None,
                Some("睡衣"),
                None,
                None,
                None,
            )
            .unwrap();
        let meta_after = engine
            .db()
            .get_reference_meta(&legacy_asset_id)
            .unwrap()
            .unwrap();
        assert_eq!(meta_after.skin_name, "睡衣");
        let asset_rec = engine.db().get_asset_record(&legacy_asset_id).unwrap();
        assert_eq!(asset_rec.character_name.as_deref(), Some("安克雷奇"));
        assert_eq!(asset_rec.skin_name.as_deref(), Some("睡衣"));
    }

    #[test]
    fn deleted_branch_does_not_resurrect_on_db_reopen() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");
        write_test_file(&work_dir, "model.pmx", b"MAIN_V1_BYTES_00001");

        let (asset_id, exp_blob_hash, exp_blob_path, main_blob_hash) = {
            let engine = VaultEngine::open(&vault_dir).unwrap();
            let ch = engine.db().upsert_character("TestChar", None, None, None).unwrap();
            let sk = engine.db().upsert_skin(&ch.id, "SkinA", None, None).unwrap();
            let var = engine
                .db()
                .upsert_variant(&sk.id, "VarA", &work_dir.to_string_lossy(), None, None, None, None, None)
                .unwrap();

            let (v_main, main_files) = engine
                .create_version_from_dir(&var.id, &work_dir, Some("main".to_string()), None, "main init".to_string(), false, None)
                .unwrap();

            write_test_file(&work_dir, "model.pmx", b"EXP_BRANCH_EXCLUSIVE_BYTES_99999");
            let (_v_exp, exp_files) = engine
                .create_version_from_dir(
                    &var.id,
                    &work_dir,
                    Some("exp-hair".to_string()),
                    None,
                    "exp branch".to_string(),
                    false,
                    None,
                )
                .unwrap();

            // Switch active version back to main so exp-hair is only reachable via its branch ref
            engine
                .db()
                .update_variant_active_version(&var.id, Some(&v_main.id), None, None)
                .unwrap();

            let (aid, _) = engine.db().resolve_asset_ids(&var.id).unwrap();
            let exp_hash = exp_files[0].blake3_hash.clone();
            let exp_blob = engine.db().get_blob(&exp_hash).unwrap().unwrap();
            let exp_path = engine
                .cas()
                .blob_path(&exp_blob.blake3_hash, exp_blob.compression)
                .unwrap();
            assert!(exp_path.is_file());

            // Delete the experimental branch ref
            engine.delete_ref(&aid, RefKind::Branch, "exp-hair").unwrap();
            let refs_after_del = engine.db().list_refs(&aid).unwrap();
            assert!(!refs_after_del.iter().any(|r| r.kind == RefKind::Branch && r.name == "exp-hair"));

            (aid, exp_hash, exp_path, main_files[0].blake3_hash.clone())
        };

        // Re-open DB -> run_v2_idempotent_backfills MUST NOT resurrect deleted branch `exp-hair`!
        let reopened = VaultEngine::open(&vault_dir).unwrap();
        let refs_reopened = reopened.db().list_refs(&asset_id).unwrap();
        assert!(
            !refs_reopened.iter().any(|r| r.kind == RefKind::Branch && r.name == "exp-hair"),
            "deleted branch must not resurrect after DB reopen"
        );

        // GC reclaims unreachable exp-hair commit and its exclusive blob from DB & disk
        let gc = reopened.gc_v2(false).unwrap();
        assert_eq!(gc.removed_versions, 1);
        assert!(gc.removed_blobs >= 1);
        assert!(!exp_blob_path.exists());
        assert!(reopened.db().get_blob(&exp_blob_hash).unwrap().is_none());
        assert!(reopened.db().get_blob(&main_blob_hash).unwrap().is_some());
        assert!(reopened.verify_vault().unwrap().ok);
    }

    #[test]
    fn selective_history_deletion_protects_refs_releases_shared_blobs_and_splices_dag() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work1 = tmp.path().join("work1");
        let work2 = tmp.path().join("work2");

        let shared_tex = vec![0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 10, 20, 30, 40, 50, 60];
        write_test_file(&work1, "tex/shared.png", &shared_tex);
        write_test_file(&work2, "tex/shared.png", &shared_tex);
        write_test_file(&work2, "other.pmx", b"OTHER_VARIANT_PMX");

        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("TestChar", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
        let var1 = engine
            .db()
            .upsert_variant(&sk.id, "Var1", &work1.to_string_lossy(), None, None, None, None, None)
            .unwrap();
        let var2 = engine
            .db()
            .upsert_variant(&sk.id, "Var2", &work2.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let (_other_v, other_files) = engine
            .create_version_from_dir(&var2.id, &work2, None, None, "var2 init".to_string(), false, None)
            .unwrap();
        let shared_hash = other_files
            .iter()
            .find(|f| f.rel_path == "tex/shared.png")
            .unwrap()
            .blake3_hash
            .clone();

        // Build a 5-commit linear history on var1/main
        write_test_file(&work1, "model.pmx", &vec![b'0'; 8192]);
        let (v0, v0_files) = engine
            .create_version_from_dir(&var1.id, &work1, None, None, "v0".to_string(), false, None)
            .unwrap();
        let v0_pmx_hash = v0_files.iter().find(|f| f.rel_path == "model.pmx").unwrap().blake3_hash.clone();

        write_test_file(&work1, "model.pmx", &vec![b'1'; 8192]);
        let (v1, v1_files) = engine
            .create_version_from_dir(&var1.id, &work1, None, None, "v1".to_string(), false, None)
            .unwrap();
        let v1_pmx_hash = v1_files.iter().find(|f| f.rel_path == "model.pmx").unwrap().blake3_hash.clone();

        write_test_file(&work1, "model.pmx", &vec![b'2'; 8192]);
        let (v2, _) = engine
            .create_version_from_dir(&var1.id, &work1, None, None, "v2 tagged".to_string(), false, None)
            .unwrap();

        write_test_file(&work1, "model.pmx", &vec![b'3'; 8192]);
        let (v3, _) = engine
            .create_version_from_dir(&var1.id, &work1, None, None, "v3 release".to_string(), true, None)
            .unwrap();

        write_test_file(&work1, "model.pmx", &vec![b'4'; 8192]);
        let (v4, _) = engine
            .create_version_from_dir(&var1.id, &work1, None, None, "v4 head".to_string(), false, None)
            .unwrap();

        let (aid1, _) = engine.db().resolve_asset_ids(&var1.id).unwrap();
        // Pin v2 with a tag
        engine
            .create_ref(&aid1, RefKind::Tag, "milestone-v2", &v2.id, true)
            .unwrap();

        // Dry-run across all 5 versions -> v2 (tag), v3 (release), v4 (HEAD+active) MUST be protected; v0 & v1 deletable
        let preview = engine
            .delete_history_versions(&DeleteVersionsInput {
                asset_id: aid1.clone(),
                version_ids: vec![v0.id.clone(), v1.id.clone(), v2.id.clone(), v3.id.clone(), v4.id.clone()],
                dry_run: true,
                skip_protected: false,
                run_gc: true,
            })
            .unwrap();
        assert!(preview.dry_run);
        assert_eq!(preview.deletable.len(), 2);
        assert_eq!(preview.protected.len(), 3);
        assert!(preview.shared_protected_files >= 1);
        assert!(preview.estimated_reclaimable_bytes > 0);
        assert!(preview.protected.iter().any(|p| p.version_id == v2.id));
        assert!(preview.protected.iter().any(|p| p.version_id == v3.id));
        assert!(preview.protected.iter().any(|p| p.version_id == v4.id));

        // Attempting real delete when a protected version (v2) is included MUST return ProtectedVersion error!
        let blocked = engine
            .delete_history_versions(&DeleteVersionsInput {
                asset_id: aid1.clone(),
                version_ids: vec![v1.id.clone(), v2.id.clone()],
                dry_run: false,
                skip_protected: false,
                run_gc: true,
            })
            .unwrap_err();
        assert!(matches!(blocked, VaultError::ProtectedVersion { .. }));
        // Verify nothing was deleted on error
        assert!(engine.db().get_version(&v1.id).is_ok());

        // Real delete of [v1] only -> tests DAG splicing: v2's parent MUST splice from v1 -> v0!
        let v1_blob = engine.db().get_blob(&v1_pmx_hash).unwrap().unwrap();
        let v1_blob_path = engine
            .cas()
            .blob_path(&v1_blob.blake3_hash, v1_blob.compression)
            .unwrap();
        assert!(v1_blob_path.is_file());

        let del_v1 = engine
            .delete_history_versions(&DeleteVersionsInput {
                asset_id: aid1.clone(),
                version_ids: vec![v1.id.clone()],
                dry_run: false,
                skip_protected: false,
                run_gc: true,
            })
            .unwrap();
        assert!(!del_v1.dry_run);
        assert_eq!(del_v1.deleted_version_ids, vec![v1.id.clone()]);
        assert!(del_v1.removed_blobs >= 1);
        assert!(del_v1.reclaimed_bytes > 0);
        assert_eq!(del_v1.reparented_commits.len(), 1);
        assert_eq!(del_v1.reparented_commits[0].commit_id, v2.id);
        assert_eq!(del_v1.reparented_commits[0].new_parents, vec![v0.id.clone()]);

        // Verify v1 & its exclusive blob are gone from DB & disk
        assert!(engine.db().get_version(&v1.id).is_err());
        assert!(engine.db().get_blob(&v1_pmx_hash).unwrap().is_none());
        assert!(!v1_blob_path.exists());

        // Verify v2 parent in DB is now v0, v0 blob still exists, shared texture intact, and vault verifies cleanly
        let v2_after = engine.db().get_version(&v2.id).unwrap();
        assert_eq!(v2_after.parent_version_id.as_deref(), Some(v0.id.as_str()));
        assert!(engine.db().get_blob(&v0_pmx_hash).unwrap().is_some());
        assert_eq!(engine.read_blob(&shared_hash).unwrap(), shared_tex);
        assert!(engine.verify_vault().unwrap().ok);
    }

    #[test]
    fn delete_variant_reclaims_exclusive_storage_and_protects_shared() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work1 = tmp.path().join("work1");
        let work2 = tmp.path().join("work2");

        let shared_tex = b"\x89PNG\r\n\x1a\nSHARED_TEX_PAYLOAD_123456";
        write_test_file(&work1, "tex/shared.png", shared_tex);
        write_test_file(&work1, "only_v1.pmx", &vec![b'X'; 4096]);
        write_test_file(&work2, "tex/shared.png", shared_tex);
        write_test_file(&work2, "only_v2.pmx", &vec![b'Y'; 4096]);

        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("CharDel", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "SkinDel", None, None).unwrap();
        let var1 = engine
            .db()
            .upsert_variant(&sk.id, "VarDel1", &work1.to_string_lossy(), None, None, None, None, None)
            .unwrap();
        let var2 = engine
            .db()
            .upsert_variant(&sk.id, "VarDel2", &work2.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let (_, f1) = engine
            .create_version_from_dir(&var1.id, &work1, None, None, "v1".to_string(), false, None)
            .unwrap();
        let (_, f2) = engine
            .create_version_from_dir(&var2.id, &work2, None, None, "v2".to_string(), false, None)
            .unwrap();

        let excl1_hash = f1.iter().find(|f| f.rel_path == "only_v1.pmx").unwrap().blake3_hash.clone();
        let shared_hash = f1.iter().find(|f| f.rel_path == "tex/shared.png").unwrap().blake3_hash.clone();
        let excl2_hash = f2.iter().find(|f| f.rel_path == "only_v2.pmx").unwrap().blake3_hash.clone();

        let excl1_blob = engine.db().get_blob(&excl1_hash).unwrap().unwrap();
        let excl1_path = engine
            .cas()
            .blob_path(&excl1_blob.blake3_hash, excl1_blob.compression)
            .unwrap();
        assert!(excl1_path.is_file());

        assert!(engine.db().delete_variant(&var1.id, false).is_err());
        engine.db().delete_variant(&var1.id, true).unwrap();
        let sweep = engine.sweep_unreferenced_storage().unwrap();
        assert_eq!(sweep.removed_blobs, 1);
        assert!(sweep.reclaimed_bytes > 0);
        assert!(!excl1_path.exists());
        assert!(engine.db().get_blob(&excl1_hash).unwrap().is_none());
        assert!(engine.db().get_blob(&shared_hash).unwrap().is_some());
        assert!(engine.db().get_blob(&excl2_hash).unwrap().is_some());
        assert!(engine.verify_vault().unwrap().ok);
    }

    #[test]
    fn gc_and_sweep_protect_inflight_uploads_active_version_and_cover_thumbnails() {
        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");

        write_test_file(&work_dir, "v1.pmx", &vec![b'A'; 4096]);
        let engine = VaultEngine::open(&vault_dir).unwrap();
        let ch = engine.db().upsert_character("SafeChar", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "SafeSkin", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "SafeVar", &work_dir.to_string_lossy(), None, None, None, None, None)
            .unwrap();

        let (v1, v1_files) = engine
            .create_version_from_dir(&var.id, &work_dir, None, None, "v1".to_string(), false, None)
            .unwrap();
        let v1_hash = v1_files[0].blake3_hash.clone();

        write_test_file(&work_dir, "v1.pmx", &vec![b'B'; 4096]);
        let (v2, _v2_files) = engine
            .create_version_from_dir(&var.id, &work_dir, None, None, "v2".to_string(), false, None)
            .unwrap();
        let (aid, _) = engine.db().resolve_asset_ids(&var.id).unwrap();

        // 1. Simulate in-flight unreferenced blob + chunk uploaded via PUT /api/blobs & PUT /api/v2/chunks
        let inflight_blob_bytes = b"INFLIGHT_UPLOAD_BLOB_PAYLOAD_123456";
        let inflight_blob_hash = CasStore::hash_bytes(inflight_blob_bytes);
        let stored_blob = engine
            .cas()
            .put_bytes_verified(&inflight_blob_hash, inflight_blob_bytes)
            .unwrap();
        engine
            .db()
            .ensure_blob_present(
                &stored_blob.blake3_hash,
                stored_blob.raw_size,
                stored_blob.stored_size,
                stored_blob.compression,
            )
            .unwrap();

        let inflight_chunk_bytes = b"INFLIGHT_UPLOAD_CHUNK_PAYLOAD_987654";
        let inflight_chunk_hash = CasStore::hash_bytes(inflight_chunk_bytes);
        let stored_chunk = engine
            .cas()
            .put_chunk_verified(&inflight_chunk_hash, inflight_chunk_bytes, true)
            .unwrap();
        engine
            .db()
            .ensure_chunk_present(
                &stored_chunk.chunk_hash,
                stored_chunk.raw_size,
                stored_chunk.stored_size,
                stored_chunk.codec,
            )
            .unwrap();

        // 2. Pin v1_hash as if a concurrent check_blobs() saw it, then delete v1 via delete_history_versions_with_pins
        let mut pins = std::collections::HashSet::new();
        pins.insert(v1_hash.clone());
        let del = engine
            .delete_history_versions_with_pins(
                &DeleteVersionsInput {
                    asset_id: aid.clone(),
                    version_ids: vec![v1.id.clone()],
                    dry_run: false,
                    skip_protected: false,
                    run_gc: true,
                },
                &pins,
            )
            .unwrap();
        assert_eq!(del.deleted_version_ids, vec![v1.id.clone()]);
        assert_eq!(del.removed_blobs, 0, "pinned blob & fresh in-flight uploads must not be swept");
        assert!(engine.db().get_blob(&v1_hash).unwrap().is_some());
        assert!(engine.db().get_blob(&inflight_blob_hash).unwrap().is_some());
        assert!(engine.db().get_chunk(&inflight_chunk_hash).unwrap().is_some());

        // 3. Simulate a detached active_version_id (no branch ref pointing to v2) and add a character cover thumbnail
        engine
            .db()
            .connection()
            .execute(
                "DELETE FROM refs WHERE asset_id = ?1",
                rusqlite::params![aid],
            )
            .unwrap();
        let cover_path = engine.cas().thumbnails_dir().join("custom_char_cover.png");
        fs::create_dir_all(engine.cas().thumbnails_dir()).unwrap();
        fs::write(&cover_path, b"\x89PNG\r\n\x1a\nCOVER").unwrap();
        engine
            .db()
            .connection()
            .execute(
                "UPDATE characters SET cover_path = ?1 WHERE id = ?2",
                rusqlite::params![cover_path.to_string_lossy().to_string(), ch.id],
            )
            .unwrap();
        let fresh_thumb = engine.cas().thumbnails_dir().join("fresh_uploading_thumb.png");
        fs::write(&fresh_thumb, b"\x89PNG\r\n\x1a\nFRESH").unwrap();

        // Run root-tracing GC -> MUST protect: active_version v2, in-flight blob & chunk, cover_path, fresh thumb!
        let gc = engine.gc_v2_with_pins(false, &pins).unwrap();
        assert_eq!(gc.removed_versions, 0, "active_version_id must be a live GC root");
        assert!(engine.db().get_version(&v2.id).is_ok());
        assert!(engine.db().get_blob(&inflight_blob_hash).unwrap().is_some());
        assert!(engine.db().get_chunk(&inflight_chunk_hash).unwrap().is_some());
        assert!(cover_path.is_file(), "characters.cover_path thumbnail must be protected");
        assert!(fresh_thumb.is_file(), "recent thumbnail within grace window must be protected");

        // 4. Verify SQL LIKE wildcard escaping (`_` must be treated literally, not as any-char wildcard!)
        let now = chrono::Utc::now().to_rfc3339();
        engine
            .db()
            .connection()
            .execute(
                "INSERT INTO assets (id, kind, name, legacy_variant_id, origin, status, created_at, updated_at)
                 VALUES ('ref_a_0001', 'reference', 'A', NULL, 'test', 'active', ?1, ?1),
                        ('refXaX0001', 'reference', 'X', NULL, 'test', 'active', ?1, ?1)",
                rusqlite::params![now],
            )
            .unwrap();
        let (resolved_id, _) = engine.db().resolve_asset_by_id_or_prefix("ref_a").unwrap();
        assert_eq!(resolved_id, "ref_a_0001");
    }

    #[test]
    fn verify_commit_deduplicates_hashes_chunked_single_pass_and_detects_corruption() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");
        fs::create_dir_all(work_dir.join("tex")).unwrap();

        // 1. Large pseudo-random compressible PMX (> 1.5 MiB) -> triggers M3 FastCDC+Zstd chunked layout
        let mut big_pmx = Vec::with_capacity(1_500_000);
        let mut lcg: u64 = 0x1234_5678_9abc_def0;
        for i in 0..1_500_000usize {
            lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1);
            big_pmx.push(((lcg >> 56) as u8 & 0x3F) ^ ((i % 29) as u8));
        }
        fs::write(work_dir.join("model.pmx"), &big_pmx).unwrap();

        // 2. Two identical textures -> should trigger within-commit unique-hash deduplication
        let tex_bytes = b"\x89PNG\r\n\x1a\nIDENTICAL_TEXTURE_PAYLOAD_001122334455";
        fs::write(work_dir.join("tex/a.png"), tex_bytes).unwrap();
        fs::write(work_dir.join("tex/b.png"), tex_bytes).unwrap();

        let engine = VaultEngine::open(&vault_root).unwrap();
        let ch = engine.db().upsert_character("大凤", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "素体", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(
                &sk.id,
                "大凤素体",
                &work_dir.to_string_lossy(),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();

        let files = collect_directory_files(&work_dir).unwrap();
        let created = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: var.id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(String::new()),
                idempotency_key: None,
                version_label: Some("v1".to_string()),
                message: "初版归档".to_string(),
                is_release: true,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files,
            })
            .unwrap();
        let v1_id = created.commit.id;

        // Full verification with 2 worker threads
        let full = engine
            .verify_commit(&v1_id, CommitVerifyMode::Full, None, Some(2))
            .unwrap();
        assert!(full.ok, "full commit verify must pass: {:?}", full);
        assert!(full.hash_verified);
        assert_eq!(full.total_files, 3);
        assert_eq!(full.verified_files, 3);
        assert_eq!(full.missing_files, 0);
        assert_eq!(full.corrupted_files, 0);
        assert_eq!(full.unique_objects_checked, 2, "identical PNGs must be verified once");
        assert_eq!(full.deduplicated_reads_skipped, 1);
        assert!(full.manifest_digest.is_some());
        assert_eq!(full.files.len(), 3);

        let pmx_entry = full
            .files
            .iter()
            .find(|f| f.rel_path == "model.pmx")
            .expect("model.pmx entry");
        assert_eq!(pmx_entry.layout_kind, LayoutKind::Chunked);
        assert_eq!(
            pmx_entry.actual_blake3.as_deref(),
            Some(pmx_entry.expected_blake3.as_str())
        );

        // Fast mode skips decompression and must explicitly report hash_verified = false
        let fast = engine
            .verify_commit(&v1_id, CommitVerifyMode::Fast, None, Some(2))
            .unwrap();
        assert!(fast.ok);
        assert!(!fast.hash_verified);
        assert!(fast.manifest_digest.is_none());
        assert!(fast.files.iter().all(|f| f.actual_blake3.is_none()));

        // only_paths filter verifies only requested subset
        let subset = engine
            .verify_commit(
                &v1_id,
                CommitVerifyMode::Full,
                Some(&["tex/a.png".to_string()]),
                None,
            )
            .unwrap();
        assert!(subset.ok);
        assert_eq!(subset.total_files, 1);
        assert_eq!(subset.files[0].rel_path, "tex/a.png");

        // Corrupt one chunk of model.pmx on disk -> Full verification must catch it & report corrupted
        let chunks = engine.db().list_file_chunks(&pmx_entry.expected_blake3).unwrap();
        assert!(!chunks.is_empty());
        let (chunk_path, _, _) = engine
            .cas()
            .locate_existing_chunk(&chunks[0].chunk_hash)
            .unwrap()
            .expect("chunk file on disk");
        let mut raw_chunk = fs::read(&chunk_path).unwrap();
        raw_chunk[0] ^= 0xFF;
        fs::write(&chunk_path, &raw_chunk).unwrap();

        let corrupted = engine
            .verify_commit(&v1_id, CommitVerifyMode::Full, None, Some(2))
            .unwrap();
        assert!(!corrupted.ok);
        assert!(!corrupted.hash_verified);
        assert!(corrupted.manifest_digest.is_none());
        assert_eq!(corrupted.corrupted_files, 1);
        let bad_pmx = corrupted
            .files
            .iter()
            .find(|f| f.rel_path == "model.pmx")
            .unwrap();
        assert_eq!(bad_pmx.status, CommitVerifyFileStatus::Corrupted);
        assert!(bad_pmx.error.is_some());
    }

    #[test]
    fn branch_composition_crud_cycle_detection_and_delete_ref_cleanup() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");
        fs::create_dir_all(&work_dir).unwrap();
        write_test_file(&work_dir, "body.pmx", b"BODY_V1");

        let engine = VaultEngine::open(&vault_root).unwrap();
        let ch = engine.db().upsert_character("安克雷奇", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "素体", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(
                &sk.id,
                "基础素体",
                &work_dir.to_string_lossy(),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let (asset_id, _) = engine.db().resolve_asset_ids(&var.id).unwrap();

        let base_v1 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(String::new()),
                idempotency_key: None,
                version_label: Some("v1".to_string()),
                message: "base v1".to_string(),
                is_release: true,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&work_dir).unwrap(),
            })
            .unwrap();

        // Create derived branch hair/披发 and chained child outfit/睡衣
        engine
            .create_ref(
                &asset_id,
                RefKind::Branch,
                "hair/披发",
                &base_v1.commit.id,
                false,
            )
            .unwrap();
        engine
            .create_ref(
                &asset_id,
                RefKind::Branch,
                "outfit/睡衣",
                &base_v1.commit.id,
                false,
            )
            .unwrap();

        // Main branch cannot be bound as derived composition
        assert!(engine
            .upsert_branch_composition(
                &asset_id,
                "main",
                &asset_id,
                "main",
                BranchComposeMode::Auto,
                false,
                true,
                &[],
            )
            .is_err());

        // Self-cycle rejected
        assert!(engine
            .upsert_branch_composition(
                &asset_id,
                "hair/披发",
                &asset_id,
                "hair/披发",
                BranchComposeMode::Auto,
                false,
                true,
                &[],
            )
            .is_err());

        let (hair_comp, hair_slots) = engine
            .upsert_branch_composition(
                &asset_id,
                "hair/披发",
                &asset_id,
                "main",
                BranchComposeMode::Auto,
                true,
                true,
                &[BranchCompositionSlotInput {
                    slot: "hair".to_string(),
                    source_kind: BranchSlotSourceKind::BranchOverlay,
                    overlay_paths: vec!["hair.pmx".to_string()],
                    ..Default::default()
                }],
            )
            .unwrap();
        assert_eq!(hair_comp.compose_mode, BranchComposeMode::Auto);
        assert!(hair_comp.auto_sync);
        assert_eq!(hair_slots.len(), 1);

        let (outfit_comp, _) = engine
            .upsert_branch_composition(
                &asset_id,
                "outfit/睡衣",
                &asset_id,
                "hair/披发",
                BranchComposeMode::FileOverlay,
                false,
                true,
                &[],
            )
            .unwrap();

        // Indirect cycle (hair/披发 -> outfit/睡衣 -> hair/披发) rejected
        assert!(engine
            .upsert_branch_composition(
                &asset_id,
                "hair/披发",
                &asset_id,
                "outfit/睡衣",
                BranchComposeMode::Auto,
                false,
                true,
                &[],
            )
            .is_err());

        // Max depth 8 guard: build chain main -> d1 -> d2 -> ... -> d8 (allowed), d9 (rejected)
        let mut prev_branch = "main".to_string();
        for i in 1..=8 {
            let bname = format!("chain/d{i}");
            engine
                .upsert_branch_composition(
                    &asset_id,
                    &bname,
                    &asset_id,
                    &prev_branch,
                    BranchComposeMode::FileOverlay,
                    false,
                    true,
                    &[],
                )
                .unwrap();
            prev_branch = bname;
        }
        assert!(engine
            .upsert_branch_composition(
                &asset_id,
                "chain/d9",
                &asset_id,
                &prev_branch,
                BranchComposeMode::FileOverlay,
                false,
                true,
                &[],
            )
            .is_err());

        // Reopen DB to verify schema idempotency and persistence
        drop(engine);
        let engine = VaultEngine::open(&vault_root).unwrap();
        assert!(engine.get_branch_composition(&hair_comp.id).unwrap().is_some());
        assert_eq!(
            engine
                .list_dependent_branch_compositions(&asset_id, Some("main"))
                .unwrap()
                .len(),
            2 // hair/披发 + chain/d1
        );

        // Delete hair/披发 -> its composition row is deleted (slots cascaded),
        // while outfit/睡衣 gracefully reports upstream_missing!
        engine
            .delete_ref(&asset_id, RefKind::Branch, "hair/披发")
            .unwrap();
        assert!(engine.get_branch_composition(&hair_comp.id).unwrap().is_none());
        let outfit_summary = engine.get_branch_composition_summary(&outfit_comp.id).unwrap();
        assert_eq!(outfit_summary.drift_status, BranchDriftStatus::UpstreamMissing);

        // Delete composition metadata explicitly
        assert!(engine.delete_branch_composition(&outfit_comp.id).unwrap());
        assert!(!engine.delete_branch_composition(&outfit_comp.id).unwrap());
    }

    #[test]
    fn branch_composition_drift_transitions_gc_roots_and_saved_assemblies() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let base_dir = tmp.path().join("base");
        let part_dir = tmp.path().join("part");
        fs::create_dir_all(&base_dir).unwrap();
        fs::create_dir_all(&part_dir).unwrap();
        write_test_file(&base_dir, "body.pmx", b"BASE_BODY_V1");
        write_test_file(&part_dir, "hair.pmx", b"HAIR_PART_V1");

        let engine = VaultEngine::open(&vault_root).unwrap();
        let ch = engine.db().upsert_character("信浓", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "素体", None, None).unwrap();
        let base_var = engine
            .db()
            .upsert_variant(
                &sk.id,
                "信浓素体",
                &base_dir.to_string_lossy(),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let (base_asset_id, _) = engine.db().resolve_asset_ids(&base_var.id).unwrap();

        let (part_asset_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "信浓长发部件",
                &part_dir.to_string_lossy(),
                "extracted",
                &["hair".to_string()],
            )
            .unwrap();

        // Commit base v1 and part p1
        let base_v1 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: base_asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(String::new()),
                idempotency_key: None,
                version_label: Some("v1".to_string()),
                message: "base v1".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&base_dir).unwrap(),
            })
            .unwrap();
        let part_p1 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: part_asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(String::new()),
                idempotency_key: None,
                version_label: Some("p1".to_string()),
                message: "part p1".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&part_dir).unwrap(),
            })
            .unwrap();

        // Also create a pinned part commit (to test GC root protection for pinned_commit_id)
        write_test_file(&part_dir, "hair.pmx", b"HAIR_PART_PINNED_V1");
        let part_pinned = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: part_asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(part_p1.commit.id.clone()),
                idempotency_key: None,
                version_label: Some("p2".to_string()),
                message: "part p2".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&part_dir).unwrap(),
            })
            .unwrap();

        // Create branch hair/长发 from base v1
        engine
            .create_ref(
                &base_asset_id,
                RefKind::Branch,
                "hair/长发",
                &base_v1.commit.id,
                false,
            )
            .unwrap();
        let branch_sync_1 = engine
            .create_commit_from_entries(
                &base_asset_id,
                "hair/长发",
                &[base_v1.commit.id.clone()],
                Some("h1"),
                "sync base v1 + part p2",
                false,
                Some("branch_sync:main@v1"),
                vec![SynthesizedCommitEntry {
                    rel_path: "body.pmx".to_string(),
                    role: FileRole::Pmx,
                    source: CommitEntrySource::RawBytes {
                        bytes: b"ASSEMBLED_H1".to_vec(),
                    },
                }],
            )
            .unwrap();
        engine
            .db()
            .replace_assembly_slots(
                &branch_sync_1.commit.id,
                &[AssemblySlotRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: branch_sync_1.commit.id.clone(),
                    slot: "hair".to_string(),
                    ordinal: 0,
                    target_asset_id: part_asset_id.clone(),
                    target_commit_id: part_pinned.commit.id.clone(),
                    parameters: serde_json::json!({}),
                }],
            )
            .unwrap();

        let (comp, _) = engine
            .upsert_branch_composition(
                &base_asset_id,
                "hair/长发",
                &base_asset_id,
                "main",
                BranchComposeMode::PmxAssemble,
                true,
                true,
                &[BranchCompositionSlotInput {
                    slot: "hair".to_string(),
                    ordinal: 0,
                    source_kind: BranchSlotSourceKind::PartAsset,
                    target_asset_id: Some(part_asset_id.clone()),
                    target_branch_name: Some("main".to_string()),
                    pinned_commit_id: Some(part_p1.commit.id.clone()),
                    tracking_mode: BranchSlotTrackingMode::FollowBranch,
                    strip_base_materials: vec!["旧头发".to_string()],
                    ..Default::default()
                }],
            )
            .unwrap();

        // Synced state -> up_to_date
        engine
            .update_branch_composition_sync_state(
                &comp.id,
                Some(&base_v1.commit.id),
                Some(&branch_sync_1.commit.id),
                "synced",
                "已同步",
                None,
            )
            .unwrap();
        let g0 = engine.get_asset_graph(&base_asset_id).unwrap();
        assert_eq!(g0.branch_compositions.len(), 1);
        assert_eq!(g0.branch_compositions[0].drift_status, BranchDriftStatus::UpToDate);
        assert_eq!(g0.dependent_branches.len(), 1);
        assert_eq!(g0.dependent_branches[0].drift_status, BranchDriftStatus::UpToDate);

        // Verify GC root protection includes BOTH last_synced_base_commit_id and pinned_commit_id!
        let gc_roots = engine.db().list_all_referenced_target_commits().unwrap();
        assert!(gc_roots.contains(&base_v1.commit.id));
        assert!(gc_roots.contains(&part_p1.commit.id));

        // Advance part only -> part_updated
        write_test_file(&part_dir, "hair.pmx", b"HAIR_PART_V3");
        let part_p3 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: part_asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(part_pinned.commit.id.clone()),
                idempotency_key: None,
                version_label: Some("p3".to_string()),
                message: "part p3".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&part_dir).unwrap(),
            })
            .unwrap();
        let g1 = engine.get_asset_graph(&base_asset_id).unwrap();
        assert_eq!(g1.branch_compositions[0].drift_status, BranchDriftStatus::PartUpdated);
        assert_eq!(g1.branch_compositions[0].outdated_slots, vec!["hair".to_string()]);

        // Advance base too -> both_updated
        write_test_file(&base_dir, "body.pmx", b"BASE_BODY_V2");
        let base_v2 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: base_asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(base_v1.commit.id.clone()),
                idempotency_key: None,
                version_label: Some("v2".to_string()),
                message: "base v2".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&base_dir).unwrap(),
            })
            .unwrap();
        let g2 = engine.get_asset_graph(&base_asset_id).unwrap();
        assert_eq!(g2.branch_compositions[0].drift_status, BranchDriftStatus::BothUpdated);

        // Simulate syncing part to p3 while keeping base at v1 -> base_updated
        let branch_sync_2 = engine
            .create_commit_from_entries(
                &base_asset_id,
                "hair/长发",
                &[branch_sync_1.commit.id.clone()],
                Some("h2"),
                "sync part p3",
                false,
                Some("branch_sync:part@p3"),
                vec![SynthesizedCommitEntry {
                    rel_path: "body.pmx".to_string(),
                    role: FileRole::Pmx,
                    source: CommitEntrySource::RawBytes {
                        bytes: b"ASSEMBLED_H2".to_vec(),
                    },
                }],
            )
            .unwrap();
        engine
            .db()
            .replace_assembly_slots(
                &branch_sync_2.commit.id,
                &[AssemblySlotRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: branch_sync_2.commit.id.clone(),
                    slot: "hair".to_string(),
                    ordinal: 0,
                    target_asset_id: part_asset_id.clone(),
                    target_commit_id: part_p3.commit.id.clone(),
                    parameters: serde_json::json!({}),
                }],
            )
            .unwrap();
        engine
            .update_branch_composition_sync_state(
                &comp.id,
                Some(&base_v1.commit.id),
                Some(&branch_sync_2.commit.id),
                "synced",
                "已更新部件",
                None,
            )
            .unwrap();
        let g3 = engine.get_asset_graph(&base_asset_id).unwrap();
        assert_eq!(g3.branch_compositions[0].drift_status, BranchDriftStatus::BaseUpdated);

        // Sync base to v2 -> back to up_to_date
        engine
            .update_branch_composition_sync_state(
                &comp.id,
                Some(&base_v2.commit.id),
                Some(&branch_sync_2.commit.id),
                "synced",
                "已同步素体 v2",
                None,
            )
            .unwrap();
        let g4 = engine.get_asset_graph(&base_asset_id).unwrap();
        assert_eq!(g4.branch_compositions[0].drift_status, BranchDriftStatus::UpToDate);

        // Verify saved assemblies helper returns outfit/scene assets with slots & deps
        let (outfit_asset_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "outfit",
                "信浓常服搭配",
                &tmp.path().join("outfit").to_string_lossy(),
                "assembly",
                &["daily".to_string()],
            )
            .unwrap();
        let outfit_c1 = engine
            .create_commit_from_entries(
                &outfit_asset_id,
                "main",
                &[],
                Some("v1"),
                "saved outfit",
                true,
                None,
                vec![SynthesizedCommitEntry {
                    rel_path: "assembly_manifest.json".to_string(),
                    role: FileRole::Other,
                    source: CommitEntrySource::RawBytes {
                        bytes: b"{}".to_vec(),
                    },
                }],
            )
            .unwrap();
        engine
            .db()
            .replace_assembly_slots(
                &outfit_c1.commit.id,
                &[AssemblySlotRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: outfit_c1.commit.id.clone(),
                    slot: "hair".to_string(),
                    ordinal: 0,
                    target_asset_id: part_asset_id.clone(),
                    target_commit_id: part_p3.commit.id.clone(),
                    parameters: serde_json::json!({}),
                }],
            )
            .unwrap();
        engine
            .db()
            .replace_commit_dependencies(
                &outfit_c1.commit.id,
                &[DependencyRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: outfit_c1.commit.id.clone(),
                    target_asset_id: base_asset_id.clone(),
                    target_commit_id: base_v2.commit.id.clone(),
                    role: "base_body".to_string(),
                    required: true,
                    rel_path_override: None,
                    notes: String::new(),
                }],
            )
            .unwrap();
        let saved = engine.list_saved_assemblies().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].asset_id, outfit_asset_id);
        assert_eq!(saved[0].kind, "outfit");
        assert_eq!(saved[0].slots.len(), 1);
        assert_eq!(saved[0].dependencies.len(), 1);

        // Verify serde JSON camelCase & snake_case enum formatting
        let json = serde_json::to_value(&g2.branch_compositions[0]).unwrap();
        assert_eq!(json["driftStatus"], "both_updated");
        assert_eq!(json["composeMode"], "pmx_assemble");
        assert_eq!(json["outdatedSlots"], serde_json::json!(["hair"]));
        assert_eq!(json["slots"][0]["sourceKind"], "part_asset");
        assert_eq!(json["slots"][0]["trackingMode"], "follow_branch");
    }

    #[test]
    fn delete_variant_with_same_asset_derived_provenance_and_protection_reasons() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let work_dir = tmp.path().join("work");
        fs::create_dir_all(&work_dir).unwrap();
        write_test_file(&work_dir, "body.pmx", b"CHAR_BODY_V1");

        let engine = VaultEngine::open(&vault_root).unwrap();
        let ch = engine.db().upsert_character("信浓", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "默认", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(
                &sk.id,
                "主版",
                &work_dir.to_string_lossy(),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let (asset_id, _) = engine.db().resolve_asset_ids(&var.id).unwrap();

        let base_v1 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(String::new()),
                idempotency_key: None,
                version_label: Some("v1".to_string()),
                message: "base v1".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&work_dir).unwrap(),
            })
            .unwrap();

        // Advance main so base_v1 is not HEAD/active, ensuring protection reasons isolate composition locks.
        write_test_file(&work_dir, "body.pmx", b"CHAR_BODY_V2");
        let base_v2 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(base_v1.commit.id.clone()),
                idempotency_key: None,
                version_label: Some("v2".to_string()),
                message: "base v2".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&work_dir).unwrap(),
            })
            .unwrap();

        // Create a same-asset derived branch commit referencing base_v1 (earlier rowid) via
        // BOTH dependencies (base_body) and assembly_slots.
        engine
            .create_ref(
                &asset_id,
                RefKind::Branch,
                "hair/披发",
                &base_v1.commit.id,
                false,
            )
            .unwrap();
        let sync_c1 = engine
            .create_commit_from_entries(
                &asset_id,
                "hair/披发",
                &[base_v1.commit.id.clone()],
                Some("h1"),
                "same-asset derived sync",
                false,
                Some("branch_sync:main@v1"),
                vec![SynthesizedCommitEntry {
                    rel_path: "body.pmx".to_string(),
                    role: FileRole::Pmx,
                    source: CommitEntrySource::RawBytes {
                        bytes: b"DERIVED_SYNC_H1".to_vec(),
                    },
                }],
            )
            .unwrap();
        engine
            .db()
            .replace_commit_dependencies(
                &sync_c1.commit.id,
                &[DependencyRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: sync_c1.commit.id.clone(),
                    target_asset_id: asset_id.clone(),
                    target_commit_id: base_v1.commit.id.clone(),
                    role: "base_body".to_string(),
                    required: true,
                    rel_path_override: None,
                    notes: String::new(),
                }],
            )
            .unwrap();
        engine
            .db()
            .replace_assembly_slots(
                &sync_c1.commit.id,
                &[AssemblySlotRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    owner_commit_id: sync_c1.commit.id.clone(),
                    slot: "hair".to_string(),
                    ordinal: 0,
                    target_asset_id: asset_id.clone(),
                    target_commit_id: base_v2.commit.id.clone(),
                    parameters: serde_json::json!({}),
                }],
            )
            .unwrap();

        // Separate asset with a composition pinning base_v1 (last_synced_base) and a standalone part commit
        let part_dir = tmp.path().join("part");
        fs::create_dir_all(&part_dir).unwrap();
        write_test_file(&part_dir, "acc.pmx", b"ACC_V1");
        let (part_asset_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "挂件部件",
                &part_dir.to_string_lossy(),
                "extracted",
                &[],
            )
            .unwrap();
        let part_v1 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: part_asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(String::new()),
                idempotency_key: None,
                version_label: Some("p1".to_string()),
                message: "part p1".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&part_dir).unwrap(),
            })
            .unwrap();
        write_test_file(&part_dir, "acc.pmx", b"ACC_V2");
        let _part_v2 = engine
            .create_commit_v2(CreateCommitV2Input {
                asset_id: part_asset_id.clone(),
                branch_name: "main".to_string(),
                expected_head_id: Some(part_v1.commit.id.clone()),
                idempotency_key: None,
                version_label: Some("p2".to_string()),
                message: "part p2".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: collect_directory_files(&part_dir).unwrap(),
            })
            .unwrap();

        let (comp, _) = engine
            .upsert_branch_composition(
                &asset_id,
                "hair/披发",
                &asset_id,
                "main",
                BranchComposeMode::PmxAssemble,
                false,
                true,
                &[BranchCompositionSlotInput {
                    slot: "accessory".to_string(),
                    ordinal: 0,
                    source_kind: BranchSlotSourceKind::PartAsset,
                    target_asset_id: Some(part_asset_id.clone()),
                    target_branch_name: Some("main".to_string()),
                    pinned_commit_id: Some(part_v1.commit.id.clone()),
                    tracking_mode: BranchSlotTrackingMode::PinnedCommit,
                    ..Default::default()
                }],
            )
            .unwrap();
        engine
            .update_branch_composition_sync_state(
                &comp.id,
                Some(&base_v1.commit.id),
                Some(&sync_c1.commit.id),
                "synced",
                "已同步",
                None,
            )
            .unwrap();

        // list_commit_protection_reasons must protect last_synced_base_commit_id and pinned_commit_id.
        let base_var_rec = engine.db().get_variant(&var.id).unwrap();
        let base_v1_ver = engine.db().get_version(&base_v1.commit.id).unwrap();
        let base_reasons = engine
            .db()
            .list_commit_protection_reasons(&asset_id, &base_var_rec, &base_v1_ver)
            .unwrap();
        assert!(
            base_reasons
                .iter()
                .any(|r| r.contains("派生分支同步基线")),
            "expected last_synced_base_commit_id protection reason, got: {base_reasons:?}"
        );
        let (_, part_var_id) = engine.db().resolve_asset_ids(&part_asset_id).unwrap();
        let part_var_rec = engine
            .db()
            .get_variant(part_var_id.as_deref().unwrap())
            .unwrap();
        let part_v1_ver = engine.db().get_version(&part_v1.commit.id).unwrap();
        let part_reasons = engine
            .db()
            .list_commit_protection_reasons(&part_asset_id, &part_var_rec, &part_v1_ver)
            .unwrap();
        assert!(
            part_reasons
                .iter()
                .any(|r| r.contains("派生分支锁定部件提交")),
            "expected pinned_commit_id protection reason, got: {part_reasons:?}"
        );

        // Deleting the variant with force=true must succeed cleanly without FK RESTRICT failure.
        engine.db().delete_variant(&var.id, true).unwrap();
        assert!(engine.db().get_variant(&var.id).is_err());

        // After variant deletion (which cascaded branch_compositions -> slots), part_v1 is no longer pinned.
        let part_reasons_after = engine
            .db()
            .list_commit_protection_reasons(&part_asset_id, &part_var_rec, &part_v1_ver)
            .unwrap();
        assert!(
            !part_reasons_after
                .iter()
                .any(|r| r.contains("派生分支锁定部件提交")),
            "unexpected pinned protection reason after variant delete: {part_reasons_after:?}"
        );
    }

    #[test]
    fn open_range_reader_streams_whole_blob_and_chunked_across_boundaries() {
        use std::io::Read;

        fn assert_send_static<T: Read + Send + 'static>() {}
        assert_send_static::<ArchivedRangeReader>();

        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let src_dir = tmp.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();

        // 1. WholeBlob::None (PNG magic header)
        let mut raw_data = b"\x89PNG\r\n\x1a\n".to_vec();
        for i in 0..40_000u32 {
            raw_data.push((i.wrapping_mul(31) & 0xFF) as u8);
        }
        let raw_path = write_test_file(&src_dir, "tex.png", &raw_data);
        let raw_info = engine.cas().put_file(&raw_path).unwrap();
        assert_eq!(raw_info.compression, CompressionKind::None);
        engine
            .db()
            .ensure_blob_present(
                &raw_info.blake3_hash,
                raw_info.raw_size,
                raw_info.stored_size,
                raw_info.compression,
            )
            .unwrap();
        let raw_handle =
            open_archived_file(engine.db(), engine.cas(), &raw_info.blake3_hash).unwrap();
        for (start, end) in [(0, 0), (0, 63), (500, 12345), (0, raw_data.len() as u64 - 1)] {
            let mut reader = raw_handle.open_range_reader(start, end).unwrap();
            let mut out = Vec::new();
            // Small read buffer exercises multi-read loop
            let mut buf = [0u8; 257];
            loop {
                let n = reader.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
            assert_eq!(out, raw_data[start as usize..=end as usize]);
        }
        assert!(raw_handle.open_range_reader(10, 5).is_err());
        assert!(raw_handle
            .open_range_reader(0, raw_data.len() as u64)
            .is_err());

        // 2. WholeBlob::Zstd (compressible payload)
        let zstd_data = b"MODEL_VAULT_ZSTD_RANGE_TEST_BLOCK_".repeat(5000);
        let zstd_path = write_test_file(&src_dir, "notes.txt", &zstd_data);
        let zstd_info = engine.cas().put_file(&zstd_path).unwrap();
        assert_eq!(zstd_info.compression, CompressionKind::Zstd);
        engine
            .db()
            .ensure_blob_present(
                &zstd_info.blake3_hash,
                zstd_info.raw_size,
                zstd_info.stored_size,
                zstd_info.compression,
            )
            .unwrap();
        let zstd_handle =
            open_archived_file(engine.db(), engine.cas(), &zstd_info.blake3_hash).unwrap();
        for (start, end) in [
            (0, 100),
            (70_000, 120_000),
            (zstd_data.len() as u64 - 17, zstd_data.len() as u64 - 1),
        ] {
            let mut reader = zstd_handle.open_range_reader(start, end).unwrap();
            let mut out = Vec::new();
            reader.read_to_end(&mut out).unwrap();
            assert_eq!(out, zstd_data[start as usize..=end as usize]);
        }

        // 3. Chunked file across chunk boundaries (FastCDC uncompressed .pmx)
        let mut pmx = b"PMX ".to_vec();
        let mut s: u64 = 0xCAFE_BABE_1234_5678;
        while pmx.len() < 1_400_000 {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            pmx.push((s >> 33) as u8);
        }
        let pmx_path = write_test_file(&src_dir, "char.pmx", &pmx);
        let staged =
            stage_file_default_chunked(engine.cas(), &pmx_path, &std::collections::HashSet::new())
                .unwrap();
        let (pmx_hash, _, _) = commit_staged_m3_file(engine.db(), &staged).unwrap();
        let chunks = engine.db().list_file_chunks(&pmx_hash).unwrap();
        assert!(chunks.len() >= 2, "expected multi-chunk layout");
        let boundary = chunks[1].offset;
        let ch_handle = open_archived_file(engine.db(), engine.cas(), &pmx_hash).unwrap();

        for (start, end) in [
            (0, 99),
            (boundary - 500, boundary + 500),
            (boundary, boundary + 100),
            (boundary - 100, boundary - 1),
            (0, pmx.len() as u64 - 1),
        ] {
            let mut reader = ch_handle.open_range_reader(start, end).unwrap();
            let mut out = Vec::new();
            let mut buf = [0u8; 1021];
            loop {
                let n = reader.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
            assert_eq!(out, pmx[start as usize..=end as usize]);
        }
    }

    #[test]
    fn blob_image_meta_crud_and_batched_lookup_over_500_items() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();

        assert!(engine.get_blob_image_meta("deadbeef").unwrap().is_none());
        engine
            .upsert_blob_image_meta("DEADBEEF", Some(1920), Some(1080), Some("png"), Some("image/png"))
            .unwrap();
        let rec = engine.get_blob_image_meta("deadbeef").unwrap().unwrap();
        assert_eq!(rec.width, Some(1920));
        assert_eq!(rec.height, Some(1080));
        assert_eq!(rec.format.as_deref(), Some("png"));
        assert_eq!(rec.mime.as_deref(), Some("image/png"));

        // Overwrite via upsert
        engine
            .upsert_blob_image_meta("deadbeef", Some(2048), Some(2048), Some("webp"), Some("image/webp"))
            .unwrap();
        let rec2 = engine.get_blob_image_meta("deadbeef").unwrap().unwrap();
        assert_eq!(rec2.width, Some(2048));
        assert_eq!(rec2.mime.as_deref(), Some("image/webp"));

        // Test batched lookup spanning > 500 items (exercises SQL IN chunking)
        let mut keys = Vec::with_capacity(510);
        for i in 0..510usize {
            let h = format!("{i:064x}");
            if i % 2 == 0 {
                engine
                    .upsert_blob_image_meta(&h, Some(i as u32), Some((i + 1) as u32), Some("png"), Some("image/png"))
                    .unwrap();
            }
            keys.push(h.to_ascii_uppercase());
        }
        let batch = engine.get_blob_image_meta_batch(&keys).unwrap();
        assert_eq!(batch.len(), 255);
        let sample_key = format!("{:064x}", 508usize);
        let sample = batch.get(&sample_key).unwrap();
        assert_eq!(sample.width, Some(508));
        assert_eq!(sample.height, Some(509));
    }

    #[test]
    fn put_blob_file_verified_streams_raw_png_and_precompressed_zstd() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let src = tmp.path().join("upload");
        fs::create_dir_all(&src).unwrap();

        // 1. Compressible raw temp file -> stored as Zstd, deduplicates on retry, leaves source intact
        let payload = b"STREAMING_PUT_BLOB_FILE_TEST_".repeat(4000);
        let expected_hash = CasStore::hash_bytes(&payload);
        let raw_file = write_test_file(&src, "model.bin", &payload);

        let (info1, existed1) = engine
            .put_verified_blob_file(&expected_hash, &raw_file, false, Some(payload.len() as u64))
            .unwrap();
        assert!(!existed1);
        assert_eq!(info1.compression, CompressionKind::Zstd);
        assert!(info1.stored_size < info1.raw_size);
        assert!(raw_file.is_file(), "source temp file must remain untouched");
        assert_eq!(
            engine
                .cas()
                .read_blob_bytes(&expected_hash, Some(CompressionKind::Zstd))
                .unwrap(),
            payload
        );

        let (info2, existed2) = engine
            .put_verified_blob_file(&expected_hash, &raw_file, false, None)
            .unwrap();
        assert!(existed2);
        assert!(info2.deduplicated);

        // Wrong hash & wrong expected_raw_size must fail
        assert!(engine
            .put_verified_blob_file(&"0".repeat(64), &raw_file, false, None)
            .is_err());
        assert!(engine
            .put_verified_blob_file(&expected_hash, &raw_file, false, Some(123))
            .is_err());

        // 2. PNG magic bytes -> stored raw without wasted Zstd compression
        let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &vec![0xAA; 1024]].concat();
        let png_hash = CasStore::hash_bytes(&png);
        let png_file = write_test_file(&src, "upload.tmp", &png);
        let (png_info, png_existed) = engine
            .put_verified_blob_file(&png_hash, &png_file, false, Some(png.len() as u64))
            .unwrap();
        assert!(!png_existed);
        assert_eq!(png_info.compression, CompressionKind::None);

        // 3. Pre-compressed Zstd file -> verified by streaming decompress & stored verbatim as .zst
        let raw_z = b"PRECOMPRESSED_STREAM_TEST_".repeat(5000);
        let raw_z_hash = CasStore::hash_bytes(&raw_z);
        let zstd_bytes = zstd::bulk::compress(&raw_z, 3).unwrap();
        let zstd_file = write_test_file(&src, "payload.zst", &zstd_bytes);
        let (z_info, z_existed) = engine
            .put_verified_blob_file(&raw_z_hash, &zstd_file, true, Some(raw_z.len() as u64))
            .unwrap();
        assert!(!z_existed);
        assert_eq!(z_info.compression, CompressionKind::Zstd);
        assert_eq!(z_info.raw_size, raw_z.len() as u64);
        assert_eq!(z_info.stored_size, zstd_bytes.len() as u64);
        assert_eq!(
            engine
                .cas()
                .read_blob_bytes(&raw_z_hash, Some(CompressionKind::Zstd))
                .unwrap(),
            raw_z
        );

        // Reject corrupt / wrong hash precompressed file
        let bad_z = write_test_file(&src, "bad.zst", b"not-zstd-data");
        assert!(engine
            .put_verified_blob_file(&raw_z_hash, &bad_z, true, None)
            .is_err());
        assert!(engine
            .put_verified_blob_file(&"f".repeat(64), &zstd_file, true, None)
            .is_err());
    }

    #[test]
    fn export_shadow_invariants_cross_asset_main_and_drift() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let ch = engine.db().upsert_character("Shinano", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
        let src_var = engine
            .db()
            .upsert_variant(&sk.id, "SourceBL", "work/src", None, None, None, None, None)
            .unwrap();
        let pmx_var = engine
            .db()
            .upsert_variant(&sk.id, "ExportPMX", "work/pmx", None, None, None, None, None)
            .unwrap();

        let src_dir = tmp.path().join("src_bl");
        let pmx_dir = tmp.path().join("pmx_out");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&pmx_dir).unwrap();
        write_test_file(&src_dir, "model.blend", b"BLENDER-v1");
        write_test_file(&pmx_dir, "model.pmx", b"PMX-v1");

        let (src_v1, _) = engine
            .create_version_from_dir(
                &src_var.id,
                &src_dir,
                Some("main".to_string()),
                Some("v1.0".to_string()),
                "source v1".to_string(),
                false,
                None,
            )
            .unwrap();
        let (pmx_v1, _) = engine
            .create_version_from_dir(
                &pmx_var.id,
                &pmx_dir,
                Some("main".to_string()),
                Some("v1.0".to_string()),
                "pmx v1".to_string(),
                false,
                None,
            )
            .unwrap();

        // Same-asset `main` remains forbidden even for export_shadow
        assert!(engine
            .upsert_branch_composition_with_role(
                &src_var.id,
                "main",
                &src_var.id,
                "main",
                BranchRole::ExportShadow,
                BranchComposeMode::Auto,
                true,
                true,
                &[],
            )
            .is_err());

        // Cross-asset `main` allowed for export_shadow and ALWAYS forces auto_sync = false
        let (comp, _) = engine
            .upsert_branch_composition_with_role(
                &pmx_var.id,
                "main",
                &src_var.id,
                "main",
                BranchRole::ExportShadow,
                BranchComposeMode::Auto,
                true, // requested true, must be forced false
                true,
                &[],
            )
            .unwrap();
        assert_eq!(comp.branch_role, BranchRole::ExportShadow);
        assert!(!comp.auto_sync);

        // Cycle check must reject src_var:main -> pmx_var:main
        assert!(engine
            .upsert_branch_composition_with_role(
                &src_var.id,
                "main",
                &pmx_var.id,
                "main",
                BranchRole::ExportShadow,
                BranchComposeMode::Auto,
                false,
                true,
                &[],
            )
            .is_err());

        // Drift starts as BaseUpdated before first sync alignment
        let summary_before = engine.get_branch_composition_summary(&comp.id).unwrap();
        assert_eq!(summary_before.branch_role, BranchRole::ExportShadow);
        assert!(!summary_before.auto_sync);
        assert_eq!(summary_before.drift_status, BranchDriftStatus::BaseUpdated);

        // Align to src_v1 -> UpToDate
        engine
            .update_branch_composition_sync_state(
                &comp.id,
                Some(&src_v1.id),
                Some(&pmx_v1.id),
                "synced",
                "aligned to v1.0",
                None,
            )
            .unwrap();
        let summary_synced = engine.get_branch_composition_summary(&comp.id).unwrap();
        assert_eq!(summary_synced.drift_status, BranchDriftStatus::UpToDate);

        // Verify serde roundtrip uses snake_case branchRole
        let json = serde_json::to_value(&summary_synced).unwrap();
        assert_eq!(json["branchRole"], "export_shadow");

        // Advance source branch -> BaseUpdated on both summary & dependent listing
        write_test_file(&src_dir, "model.blend", b"BLENDER-v2");
        let (src_v2, _) = engine
            .create_version_from_dir(
                &src_var.id,
                &src_dir,
                Some("main".to_string()),
                Some("v2.0".to_string()),
                "source v2".to_string(),
                false,
                None,
            )
            .unwrap();
        let deps = engine
            .list_dependent_branch_compositions(&src_var.id, Some("main"))
            .unwrap();
        assert_eq!(deps.len(), 1);
        assert_eq!(deps[0].branch_role, BranchRole::ExportShadow);
        assert!(!deps[0].auto_sync);
        assert_eq!(deps[0].drift_status, BranchDriftStatus::BaseUpdated);
        assert!(deps[0].is_cross_asset);

        // Non-main upstream branch deleted -> UpstreamMissing
        engine
            .create_ref(&src_var.id, RefKind::Branch, "dev-bl", &src_v2.id, false)
            .unwrap();
        let (comp_dev, _) = engine
            .upsert_branch_composition_with_role(
                &pmx_var.id,
                "pmx/dev-bl",
                &src_var.id,
                "dev-bl",
                BranchRole::ExportShadow,
                BranchComposeMode::Auto,
                false,
                true,
                &[],
            )
            .unwrap();
        engine.delete_ref(&src_var.id, RefKind::Branch, "dev-bl").unwrap();
        let summary_missing = engine.get_branch_composition_summary(&comp_dev.id).unwrap();
        assert_eq!(summary_missing.drift_status, BranchDriftStatus::UpstreamMissing);
    }

    #[test]
    fn upsert_commit_dependency_by_role_preserves_other_roles() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let ch = engine.db().upsert_character("Test", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
        let src_var = engine.db().upsert_variant(&sk.id, "Src", "work/s", None, None, None, None, None).unwrap();
        let part_var = engine.db().upsert_variant(&sk.id, "Part", "work/p", None, None, None, None, None).unwrap();
        let pmx_var = engine.db().upsert_variant(&sk.id, "Pmx", "work/x", None, None, None, None, None).unwrap();

        let d1 = tmp.path().join("d1");
        let d2 = tmp.path().join("d2");
        let d3 = tmp.path().join("d3");
        for d in [&d1, &d2, &d3] {
            fs::create_dir_all(d).unwrap();
        }
        write_test_file(&d1, "a.blend", b"A1");
        write_test_file(&d2, "p.pmx", b"P1");
        write_test_file(&d3, "o.pmx", b"O1");

        let (src_v1, _) = engine
            .create_version_from_dir(&src_var.id, &d1, None, Some("v1".into()), "s1".into(), false, None)
            .unwrap();
        write_test_file(&d1, "a.blend", b"A2");
        let (src_v2, _) = engine
            .create_version_from_dir(&src_var.id, &d1, None, Some("v2".into()), "s2".into(), false, None)
            .unwrap();
        let (part_v1, _) = engine
            .create_version_from_dir(&part_var.id, &d2, None, Some("v1".into()), "p1".into(), false, None)
            .unwrap();
        let (pmx_v1, _) = engine
            .create_version_from_dir(&pmx_var.id, &d3, None, Some("v1".into()), "x1".into(), false, None)
            .unwrap();

        // Seed an unrelated role
        engine
            .upsert_commit_dependency_by_role(
                &pmx_v1.id,
                "part_slot",
                &DependencyRecord {
                    id: String::new(),
                    owner_commit_id: pmx_v1.id.clone(),
                    target_asset_id: part_var.id.clone(),
                    target_commit_id: part_v1.id.clone(),
                    role: "part_slot".to_string(),
                    required: true,
                    rel_path_override: None,
                    notes: "kept".to_string(),
                },
            )
            .unwrap();

        // Upsert exported_from -> src_v1
        engine
            .upsert_commit_dependency_by_role(
                &pmx_v1.id,
                "exported_from",
                &DependencyRecord {
                    id: String::new(),
                    owner_commit_id: pmx_v1.id.clone(),
                    target_asset_id: src_var.id.clone(),
                    target_commit_id: src_v1.id.clone(),
                    role: "exported_from".to_string(),
                    required: false,
                    rel_path_override: None,
                    notes: "first".to_string(),
                },
            )
            .unwrap();

        // Update exported_from -> src_v2; part_slot must remain intact
        engine
            .upsert_commit_dependency_by_role(
                &pmx_v1.id,
                "exported_from",
                &DependencyRecord {
                    id: String::new(),
                    owner_commit_id: pmx_v1.id.clone(),
                    target_asset_id: src_var.id.clone(),
                    target_commit_id: src_v2.id.clone(),
                    role: "exported_from".to_string(),
                    required: false,
                    rel_path_override: None,
                    notes: "updated".to_string(),
                },
            )
            .unwrap();

        let all_deps = engine.db().list_commit_dependencies(&pmx_v1.id).unwrap();
        assert_eq!(all_deps.len(), 2);
        assert!(all_deps
            .iter()
            .any(|d| d.role == "part_slot" && d.target_commit_id == part_v1.id));
        assert!(all_deps
            .iter()
            .any(|d| d.role == "exported_from" && d.target_commit_id == src_v2.id));

        assert!(engine
            .list_dependents_by_target_commit(&src_v1.id, Some("exported_from"))
            .unwrap()
            .is_empty());
        let found = engine
            .list_dependents_by_target_commit(&src_v2.id, Some("exported_from"))
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].owner_commit_id, pmx_v1.id);

        let all_targeting_part = engine
            .list_dependents_by_target_commit(&part_v1.id, None)
            .unwrap();
        assert_eq!(all_targeting_part.len(), 1);
        assert_eq!(all_targeting_part[0].role, "part_slot");
    }

    #[test]
    fn blob_preview_glbs_crud_and_gc_protection_and_cleanup() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let ch = engine.db().upsert_character("GlbChar", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
        let var = engine.db().upsert_variant(&sk.id, "Main", "work/g", None, None, None, None, None).unwrap();

        let src_dir = tmp.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let blend_bytes = b"BLENDER-LIVE-SOURCE-BYTES".repeat(16);
        write_test_file(&src_dir, "char.blend", &blend_bytes);

        let (v1, v1_files) = engine
            .create_version_from_dir(
                &var.id,
                &src_dir,
                Some("main".to_string()),
                Some("v1.0".to_string()),
                "blend commit".to_string(),
                false,
                None,
            )
            .unwrap();
        let live_blend_hash = v1_files[0].blake3_hash.clone();

        // Store a live GLB sidecar blob in CAS
        let live_glb_bytes = [b"glTF\x02\x00\x00\x00".as_slice(), b"LIVE_GLB_DATA"].concat();
        let live_glb_hash = CasStore::hash_bytes(&live_glb_bytes);
        engine.put_verified_blob(&live_glb_hash, &live_glb_bytes).unwrap();
        let rec = engine
            .upsert_blob_preview_glb(
                &live_blend_hash.to_ascii_uppercase(),
                &live_glb_hash.to_ascii_uppercase(),
                1234,
                987,
                live_glb_bytes.len() as u64,
                "blender-4.2-preview-v2",
            )
            .unwrap();
        assert_eq!(rec.source_blake3_hash, live_blend_hash);
        assert_eq!(rec.glb_blake3_hash, live_glb_hash);
        assert!(engine.get_blob_preview_glb(&live_blend_hash).unwrap().is_some());
        assert_eq!(engine.list_all_blob_preview_glbs().unwrap().len(), 1);

        // Also create an unreferenced `.blend` + `.glb` sidecar (simulating a purged version)
        let dead_blend_bytes = b"BLENDER-DEAD-SOURCE-BYTES".repeat(16);
        let dead_blend_hash = CasStore::hash_bytes(&dead_blend_bytes);
        write_test_file(&src_dir, "char.blend", &dead_blend_bytes);
        let (v_dead, _) = engine
            .create_version_from_dir(
                &var.id,
                &src_dir,
                Some("temp-preview".to_string()),
                Some("v0.1".to_string()),
                "dead commit".to_string(),
                false,
                None,
            )
            .unwrap();
        let dead_glb_bytes = [b"glTF\x02\x00\x00\x00".as_slice(), b"DEAD_GLB_DATA"].concat();
        let dead_glb_hash = CasStore::hash_bytes(&dead_glb_bytes);
        engine.put_verified_blob(&dead_glb_hash, &dead_glb_bytes).unwrap();
        engine
            .upsert_blob_preview_glb(
                &dead_blend_hash,
                &dead_glb_hash,
                100,
                50,
                dead_glb_bytes.len() as u64,
                "blender-4.2-preview-v2",
            )
            .unwrap();

        // Remove the temp branch ref so v_dead becomes unreachable while v1 stays live
        engine
            .delete_ref(&var.id, RefKind::Branch, "temp-preview")
            .unwrap();
        // Ensure active_version_id points at v1 so v_dead is unreachable
        engine
            .db()
            .update_variant_active_version(&var.id, Some(&v1.id), None, None)
            .unwrap();

        // Dry-run GC must protect live GLB (and report retained reason) without deleting dead row
        let dry = engine.gc_v2(true).unwrap();
        assert!(
            dry.retained_reasons
                .iter()
                .any(|r| r == "Blender 3D 预览 GLB 侧车保护: 1 项"),
            "unexpected retained_reasons: {:?}",
            dry.retained_reasons
        );
        assert!(engine.get_blob_preview_glb(&dead_blend_hash).unwrap().is_some());
        assert!(engine.cas().locate_existing_blob(&live_glb_hash).unwrap().is_some());
        assert!(engine.cas().locate_existing_blob(&dead_glb_hash).unwrap().is_some());

        // Real GC must keep live GLB intact AND delete dead sidecar row + reclaim dead GLB blob
        let real = engine.gc_v2(false).unwrap();
        assert!(real.removed_versions >= 1, "expected v_dead to be removed");
        assert!(engine.get_blob_preview_glb(&live_blend_hash).unwrap().is_some());
        assert!(engine.cas().locate_existing_blob(&live_glb_hash).unwrap().is_some());
        assert!(engine.get_blob_preview_glb(&dead_blend_hash).unwrap().is_none());
        assert!(engine.cas().locate_existing_blob(&dead_glb_hash).unwrap().is_none());

        // Legacy garbage_collect() also protects the live GLB sidecar
        let _gc_legacy = engine.garbage_collect().unwrap();
        assert!(engine.get_blob_preview_glb(&live_blend_hash).unwrap().is_some());
        assert!(engine.cas().locate_existing_blob(&live_glb_hash).unwrap().is_some());

        // Explicit delete CRUD works
        assert!(engine.delete_blob_preview_glb(&live_blend_hash).unwrap());
        assert!(!engine.delete_blob_preview_glb(&live_blend_hash).unwrap());
        assert!(engine.list_all_blob_preview_glbs().unwrap().is_empty());
        let _ = v_dead;
    }

    #[test]
    fn part_slot_registry_defaults_validation_and_protection() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = VaultEngine::open(tmp.path()).unwrap();

        // Key must be protected from generic AppSettings read/write
        assert!(VaultDb::is_protected_internal_setting_key(
            VaultDb::PART_SLOT_REGISTRY_SETTING_KEY
        ));

        let defaults = engine.get_part_slot_registry().unwrap();
        assert_eq!(defaults.len(), 11);
        let body = defaults.iter().find(|s| s.key == "body").unwrap();
        let head = defaults.iter().find(|s| s.key == "head").unwrap();
        let other = defaults.iter().find(|s| s.key == "other").unwrap();
        assert_eq!(body.role, PartSlotRole::Base);
        assert_eq!(head.role, PartSlotRole::Exclusive);
        assert_eq!(other.role, PartSlotRole::Multi);
        assert!(body.builtin && head.builtin && other.builtin);
        assert!(!body.keywords.iter().any(|k| k == "face" || k == "eye"));
        assert!(head.keywords.iter().any(|k| k == "face"));
        assert!(head.keywords.iter().any(|k| k == "eye"));

        // Custom slot + trying to drop built-ins & change body role without another base
        let custom = vec![
            PartSlotDefinition {
                key: "  Ears ".to_string(),
                label: " 兽耳 ".to_string(),
                role: PartSlotRole::Multi,
                keywords: vec!["Ear".to_string(), "ear".to_string(), "".to_string(), "兽耳".to_string()],
                default_draw_order: 65,
                builtin: true, // must be forced false
            },
            PartSlotDefinition {
                key: "body".to_string(),
                label: "基础素体".to_string(),
                role: PartSlotRole::Exclusive, // must revert to Base since no other base exists
                keywords: vec!["body".to_string()],
                default_draw_order: 10,
                builtin: false, // must be forced true
            },
        ];
        let saved = engine.save_part_slot_registry(&custom).unwrap();
        assert_eq!(saved.len(), 12); // custom + 11 built-ins re-merged
        let ears = saved.iter().find(|s| s.key == "ears").unwrap();
        assert!(!ears.builtin);
        assert_eq!(ears.label, "兽耳");
        assert_eq!(ears.keywords, vec!["ear".to_string(), "兽耳".to_string()]);
        let saved_body = saved.iter().find(|s| s.key == "body").unwrap();
        assert!(saved_body.builtin);
        assert_eq!(saved_body.role, PartSlotRole::Base);
        assert!(saved.iter().any(|s| s.key == "other"));

        // Verify generic AppSettings ignores part_slot_registry
        let mut settings = AppSettings::default();
        settings.extra.insert(
            VaultDb::PART_SLOT_REGISTRY_SETTING_KEY.to_string(),
            "[]".to_string(),
        );
        engine.db().save_app_settings(&settings).unwrap();
        let loaded = engine.db().load_app_settings(&AppSettings::default()).unwrap();
        assert!(!loaded
            .extra
            .contains_key(VaultDb::PART_SLOT_REGISTRY_SETTING_KEY));
        assert_eq!(engine.get_part_slot_registry().unwrap().len(), 12);

        // Reject invalid keys and duplicate keys
        assert!(engine
            .save_part_slot_registry(&[PartSlotDefinition {
                key: "../bad".to_string(),
                label: "Bad".to_string(),
                role: PartSlotRole::Multi,
                keywords: vec![],
                default_draw_order: 1,
                builtin: false,
            }])
            .is_err());
        assert!(engine
            .save_part_slot_registry(&[
                PartSlotDefinition {
                    key: "dup".to_string(),
                    label: "A".to_string(),
                    role: PartSlotRole::Multi,
                    keywords: vec![],
                    default_draw_order: 1,
                    builtin: false,
                },
                PartSlotDefinition {
                    key: "DUP".to_string(),
                    label: "B".to_string(),
                    role: PartSlotRole::Multi,
                    keywords: vec![],
                    default_draw_order: 2,
                    builtin: false,
                },
            ])
            .is_err());
    }

    #[test]
    fn assembly_recipe_hook_validation_and_composition_round_trip() {
        // Hook filename validation
        assert!(is_valid_assembly_hook_filename("fix_rig.py"));
        assert!(is_valid_assembly_hook_filename("A0-hook_1.py"));
        assert!(!is_valid_assembly_hook_filename("../evil.py"));
        assert!(!is_valid_assembly_hook_filename("sub/hook.py"));
        assert!(!is_valid_assembly_hook_filename("sub\\hook.py"));
        assert!(!is_valid_assembly_hook_filename("C:hook.py"));
        assert!(!is_valid_assembly_hook_filename("hook.txt"));
        assert!(!is_valid_assembly_hook_filename("_leading.py"));
        assert!(!is_valid_assembly_hook_filename("bad hook.py"));
        let mut bad_hooks = AssemblyHooksRecipe::default();
        bad_hooks.post_merge = Some("../escape.py".to_string());
        assert!(validate_assembly_hooks(&bad_hooks).is_err());

        let tmp = tempfile::tempdir().unwrap();
        let engine = VaultEngine::open(tmp.path()).unwrap();
        let ch = engine
            .db()
            .upsert_character("TestChar", None, None, None)
            .unwrap();
        let skin = engine
            .db()
            .upsert_skin(&ch.id, "Base", None, None)
            .unwrap();
        let var = engine
            .db()
            .upsert_variant(
                &skin.id,
                "Default",
                &tmp.path().to_string_lossy(),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let (v1, _) = engine
            .create_version(CreateVersionInput {
                variant_id: var.id.clone(),
                parent_version_id: None,
                branch_name: Some("main".to_string()),
                version_label: Some("v1".to_string()),
                message: "init".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![],
            })
            .unwrap();

        let mut bone_remap = std::collections::BTreeMap::new();
        bone_remap.insert("OldBone".to_string(), "NewBone".to_string());
        let mut slot_overrides = std::collections::BTreeMap::new();
        slot_overrides.insert(
            "hair".to_string(),
            SlotAssemblyOverride {
                hide_base_objects: vec!["BaseHair".to_string()],
                strip_base_materials: vec!["Mat_Hair".to_string()],
                armature_merge_policy: Some(ArmatureMergePolicy::RebindOnly),
                bone_remap_map: bone_remap.clone(),
                allow_texture_rewrite: Some(false),
                overlay_paths: vec!["hair_flow.png".to_string()],
                extra_options: std::collections::BTreeMap::new(),
            },
        );
        let recipe = AssemblyRecipeV1 {
            schema_version: 1,
            mode: AssemblyRecipeMode::ExactRestore,
            base_slot: "body".to_string(),
            strict_exact_restore: true,
            blender: Some(BlenderAssemblyRecipe {
                armature_merge_policy: ArmatureMergePolicy::MergeIncrementalBones,
                hide_base_objects: vec!["OldTop".to_string()],
                bone_remap_map: bone_remap,
                preserve_physics_helpers: true,
                prune_unused_bones: false,
                prune_orphan_physics_helpers: None,
                verify: Some(BlenderVerifyRecipe {
                    check_drivers: true,
                    check_shape_keys: true,
                    pose_test_bones: vec!["arm_L".to_string()],
                    reference_blend_path: Some("ref.blend".to_string()),
                    max_vertex_delta: Some(1e-4),
                }),
            }),
            pmx: Some(PmxAssemblyRecipe {
                material_draw_order: vec!["slot:body".to_string(), "slot:hair".to_string()],
                model_info: Some(PmxModelInfoRecipe {
                    preserve_from_base: true,
                    name_jp: Some("测试模型".to_string()),
                    ..Default::default()
                }),
                texture_policy: PmxTexturePolicy::PreserveAliases,
                display_frame_policy: PmxDisplayFramePolicy::MergeByName,
                extra_asset_paths: vec!["hair_flow.png".to_string()],
                include_doc_files: true,
            }),
            slots: slot_overrides,
            hooks: Some(AssemblyHooksRecipe {
                pre_merge: Some("prep.py".to_string()),
                post_merge: None,
                post_verify: Some("verify_hook.py".to_string()),
            }),
        };

        let (comp, _) = engine
            .upsert_branch_composition_with_recipe(
                &var.id,
                "exact-exp",
                &var.id,
                "main",
                BranchRole::Source,
                BranchComposeMode::PmxAssemble,
                false,
                true,
                Some(&recipe),
                &[],
            )
            .unwrap();
        assert_eq!(comp.recipe.as_ref(), Some(&recipe));

        // Legacy upsert without recipe parameter must preserve existing recipe_json
        let (comp_after_legacy, _) = engine
            .upsert_branch_composition_with_role(
                &var.id,
                "exact-exp",
                &var.id,
                "main",
                BranchRole::Source,
                BranchComposeMode::PmxAssemble,
                true,
                true,
                &[],
            )
            .unwrap();
        assert_eq!(comp_after_legacy.recipe.as_ref(), Some(&recipe));
        assert!(comp_after_legacy.auto_sync);

        // Summary also exposes recipe
        let summary = engine.get_branch_composition_summary(&comp.id).unwrap();
        assert_eq!(summary.recipe.as_ref(), Some(&recipe));

        // Verify JSON casing is camelCase / snake_case as frozen in #98
        let val = serde_json::to_value(&recipe).unwrap();
        assert_eq!(val["schemaVersion"], 1);
        assert_eq!(val["mode"], "exact_restore");
        assert_eq!(val["baseSlot"], "body");
        assert_eq!(val["strictExactRestore"], true);
        assert_eq!(val["pmx"]["texturePolicy"], "preserve_aliases");
        assert_eq!(val["pmx"]["displayFramePolicy"], "merge_by_name");
        assert_eq!(val["blender"]["armatureMergePolicy"], "merge_incremental_bones");

        // Consistency report DTO serde round-trip
        let report = AssemblyConsistencyReport {
            schema_version: 1,
            passed: true,
            engine: "blender-consistency-v1".to_string(),
            blender_version: "4.2.0".to_string(),
            blend_path: "out.blend".to_string(),
            summary: AssemblyConsistencySummary {
                mesh_count: 2,
                total_vertices: 1000,
                ..Default::default()
            },
            meshes: vec![AssemblyMeshConsistencyItem {
                object_name: "Body".to_string(),
                vertex_count: 600,
                ..Default::default()
            }],
            drivers_checked: 3,
            broken_drivers: vec![BrokenDriverItem {
                owner: "Face".to_string(),
                data_path: "key_blocks[\"Blink\"].value".to_string(),
                expression: "var".to_string(),
                reason: "missing target".to_string(),
            }],
            shape_key_errors: vec![],
            pose_checks: vec![PoseCheckResult {
                bone_name: "arm_L".to_string(),
                angle_deg: 45.0,
                passed: true,
                nan_vertices: 0,
                rest_radius: 1.0,
                posed_radius: 1.2,
                error: None,
            }],
            reference_parity: Some(ReferenceParityReport {
                reference_path: "ref.blend".to_string(),
                vertex_count_match: true,
                topology_match: true,
                uv_match: true,
                weight_match: true,
                shape_key_match: true,
                driver_match: true,
                max_vertex_delta: 0.0,
                tolerance: 1e-4,
                mismatches: vec![],
            }),
            missing_objects: vec![],
            missing_images: vec![],
            missing_libraries: vec![],
            warnings: vec![],
            errors: vec![],
        };
        let rjson = serde_json::to_string(&report).unwrap();
        let reparsed: AssemblyConsistencyReport = serde_json::from_str(&rjson).unwrap();
        assert_eq!(reparsed, report);

        // Keep v1 alive/used
        assert!(engine.commit_exists(&v1.id).unwrap());
    }

    #[test]
    fn composition_sync_db_helpers_fk_safety_and_stale_protection() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = VaultEngine::open(tmp.path()).unwrap();
        let ch = engine
            .db()
            .upsert_character("SyncChar", None, None, None)
            .unwrap();
        let skin = engine
            .db()
            .upsert_skin(&ch.id, "SkinA", None, None)
            .unwrap();
        let var = engine
            .db()
            .upsert_variant(
                &skin.id,
                "VarA",
                &tmp.path().to_string_lossy(),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let (v1, _) = engine
            .create_version(CreateVersionInput {
                variant_id: var.id.clone(),
                parent_version_id: None,
                branch_name: Some("main".to_string()),
                version_label: Some("v1".to_string()),
                message: "base".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![],
            })
            .unwrap();

        // Asset resolution via hint_commit_id and model names
        let resolved_by_hint = engine
            .resolve_asset_id_by_commit_or_names(
                "non-existent-id",
                "model",
                "ignored",
                None,
                None,
                None,
                Some(&v1.id),
            )
            .unwrap();
        assert_eq!(resolved_by_hint.as_deref(), Some(var.id.as_str()));

        let resolved_by_names = engine
            .resolve_asset_id_by_commit_or_names(
                "non-existent-id",
                "model",
                "ignored",
                Some("SyncChar"),
                Some("SkinA"),
                Some("VarA"),
                None,
            )
            .unwrap();
        assert_eq!(resolved_by_names.as_deref(), Some(var.id.as_str()));

        assert!(!engine.part_occurrence_exists("missing-occ").unwrap());
        assert!(!engine.commit_exists("missing-commit").unwrap());

        // First sync with missing commit/occurrence refs stores NULL + warnings (no FK failure)
        let sync_in = SyncedBranchCompositionInput {
            asset_id: var.id.clone(),
            branch_name: "alt-outfit".to_string(),
            base_asset_id: var.id.clone(),
            base_branch_name: "main".to_string(),
            branch_role: BranchRole::Source,
            compose_mode: BranchComposeMode::Auto,
            auto_sync: false,
            preserve_local_overlays: true,
            recipe: Some(AssemblyRecipeV1::default()),
            last_synced_base_commit_id: Some(v1.id.clone()),
            last_synced_branch_commit_id: Some(v1.id.clone()),
            last_sync_status: "synced".to_string(),
            last_sync_message: "ok".to_string(),
            last_sync_report: None,
            updated_at: None,
            slots: vec![BranchCompositionSlotInput {
                slot: "hair".to_string(),
                ordinal: 0,
                source_kind: BranchSlotSourceKind::PartOccurrence,
                target_asset_id: Some("missing-asset".to_string()),
                pinned_commit_id: Some("missing-commit".to_string()),
                part_occurrence_id: Some("missing-occ".to_string()),
                ..Default::default()
            }],
            force_overwrite: false,
        };
        let (c1, s1, w1) = engine.upsert_synced_branch_composition(&sync_in).unwrap();
        assert_eq!(c1.last_synced_base_commit_id.as_deref(), Some(v1.id.as_str()));
        assert_eq!(c1.last_synced_branch_commit_id.as_deref(), Some(v1.id.as_str()));
        assert_eq!(s1.len(), 1);
        assert!(s1[0].target_asset_id.is_none());
        assert!(s1[0].pinned_commit_id.is_none());
        assert!(s1[0].part_occurrence_id.is_none());
        assert!(w1.len() >= 3);

        // Second sync with NULL branch commit and force_overwrite=false preserves receiver pointers
        let stale_in = SyncedBranchCompositionInput {
            last_synced_base_commit_id: None,
            last_synced_branch_commit_id: None,
            last_sync_status: "idle".to_string(),
            last_sync_message: "".to_string(),
            force_overwrite: false,
            ..sync_in.clone()
        };
        let (c2, _, w2) = engine.upsert_synced_branch_composition(&stale_in).unwrap();
        assert_eq!(c2.id, c1.id); // natural key upsert preserves UUID!
        assert_eq!(c2.last_synced_branch_commit_id.as_deref(), Some(v1.id.as_str()));
        assert_eq!(c2.last_sync_status, "synced");
        assert!(w2.iter().any(|w| w.contains("preserved receiver sync pointers")));

        // Third sync with force_overwrite=true clears pointers
        let force_in = SyncedBranchCompositionInput {
            force_overwrite: true,
            ..stale_in
        };
        let (c3, _, _) = engine.upsert_synced_branch_composition(&force_in).unwrap();
        assert_eq!(c3.id, c1.id);
        assert!(c3.last_synced_branch_commit_id.is_none());

        // Transactional assembly slot + dependency replacement helpers
        let asm_slot = AssemblySlotRecord {
            id: uuid::Uuid::new_v4().to_string(),
            owner_commit_id: v1.id.clone(),
            slot: "body".to_string(),
            ordinal: 0,
            target_asset_id: var.id.clone(),
            target_commit_id: v1.id.clone(),
            parameters: serde_json::json!({"hideBaseObjects": []}),
        };
        engine
            .replace_assembly_slots_for_commit(&v1.id, &[asm_slot])
            .unwrap();
        let listed_slots = engine.list_assembly_slots_for_commit(&v1.id).unwrap();
        assert_eq!(listed_slots.len(), 1);
        assert_eq!(listed_slots[0].slot, "body");

        let dep = DependencyRecord {
            id: uuid::Uuid::new_v4().to_string(),
            owner_commit_id: v1.id.clone(),
            target_asset_id: var.id.clone(),
            target_commit_id: v1.id.clone(),
            role: "base".to_string(),
            required: true,
            rel_path_override: None,
            notes: "synced".to_string(),
        };
        engine
            .replace_commit_dependencies_for_commit(&v1.id, &[dep])
            .unwrap();
        assert_eq!(engine.db().list_commit_dependencies(&v1.id).unwrap().len(), 1);

        // Older updated_at must preserve newer receiver sync pointers (unless force_overwrite=true)
        let (v2, _) = engine
            .create_version(CreateVersionInput {
                variant_id: var.id.clone(),
                parent_version_id: Some(v1.id.clone()),
                branch_name: Some("main".to_string()),
                version_label: Some("v2".to_string()),
                message: "newer".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![],
            })
            .unwrap();
        let newer_ts = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let older_ts = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let newer_in = SyncedBranchCompositionInput {
            last_synced_base_commit_id: Some(v2.id.clone()),
            last_synced_branch_commit_id: Some(v2.id.clone()),
            last_sync_status: "synced".to_string(),
            last_sync_message: "newer-ok".to_string(),
            updated_at: Some(newer_ts.clone()),
            force_overwrite: false,
            ..sync_in.clone()
        };
        let (c_new, _, _) = engine.upsert_synced_branch_composition(&newer_in).unwrap();
        assert_eq!(c_new.last_synced_branch_commit_id.as_deref(), Some(v2.id.as_str()));
        assert_eq!(c_new.updated_at, newer_ts);

        let older_in = SyncedBranchCompositionInput {
            last_synced_base_commit_id: Some(v1.id.clone()),
            last_synced_branch_commit_id: Some(v1.id.clone()),
            last_sync_status: "conflict".to_string(),
            last_sync_message: "older-msg".to_string(),
            updated_at: Some(older_ts),
            force_overwrite: false,
            ..sync_in.clone()
        };
        let (c_kept, _, w_older) = engine.upsert_synced_branch_composition(&older_in).unwrap();
        assert_eq!(c_kept.last_synced_base_commit_id.as_deref(), Some(v2.id.as_str()));
        assert_eq!(c_kept.last_synced_branch_commit_id.as_deref(), Some(v2.id.as_str()));
        assert_eq!(c_kept.last_sync_status, "synced");
        assert_eq!(c_kept.last_sync_message, "newer-ok");
        assert_eq!(c_kept.updated_at, newer_ts);
        assert!(w_older.iter().any(|w| w.contains("older than existing updatedAt")));

        let older_forced = SyncedBranchCompositionInput {
            force_overwrite: true,
            ..older_in
        };
        let (c_forced, _, _) = engine.upsert_synced_branch_composition(&older_forced).unwrap();
        assert_eq!(c_forced.last_synced_branch_commit_id.as_deref(), Some(v1.id.as_str()));
        assert_eq!(c_forced.last_sync_status, "conflict");

        // update_part_binding normalizes & validates slot key
        let occ = PartOccurrenceRecord {
            id: uuid::Uuid::new_v4().to_string(),
            asset_id: var.id.clone(),
            commit_id: v1.id.clone(),
            file_id: "f1".to_string(),
            file_hash: "h1".to_string(),
            source_format: "pmx".to_string(),
            name: "FoxEars".to_string(),
            slot: "other".to_string(),
            locator_json: "{}".to_string(),
            fingerprint: "fp1".to_string(),
            vertex_count: 10,
            face_count: 5,
            materials: vec![],
            textures: vec![],
            bones: vec![],
            dependencies: vec![],
            confidence: 0.9,
            needs_review: false,
            warnings: vec![],
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        engine
            .db()
            .upsert_part_occurrence_preserving_bindings(&occ)
            .unwrap();
        let err = engine
            .db()
            .update_part_binding(
                &occ.id,
                UpdatePartBindingInput {
                    slot: Some("../Bad!".to_string()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(err.to_string().contains("INVALID_SLOT_KEY"), "unexpected err: {err}");
        let updated = engine
            .db()
            .update_part_binding(
                &occ.id,
                UpdatePartBindingInput {
                    slot: Some("  Ears_01 ".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(updated.slot, "ears_01");
    }

    #[test]
    fn author_doc_rel_path_matches_real_docs_and_excludes_assets() {
        for rel in [
            "Read me.txt",
            "使用说明.txt",
            "原皮_使用规则.txt",
            "原皮使用规则.txt",
            "平滑发束说明.txt",
            "正式版1_使用说明.txt",
            "docs/LICENSE.md",
            "nested/借物表.pdf",
            "sub/利用規約.txt",
            "CREDIT-LIST.MD",
        ] {
            assert!(
                is_author_doc_rel_path(rel),
                "Expected '{rel}' to be detected as author doc"
            );
        }

        for rel in [
            "tex/Read me.txt",
            "textures/license.txt",
            "vmd/readme.txt",
            "model/tex/使用说明.txt",
            "part_manifest.json",
            "readme.json",
            "notes.txt",
            "model.pmx",
            "texture.png",
            "README",
        ] {
            assert!(
                !is_author_doc_rel_path(rel),
                "Expected '{rel}' NOT to be detected as author doc"
            );
        }
    }

    #[test]
    fn refined_default_part_slot_definitions_and_recipe_defaults() {
        let defs = default_part_slot_definitions();
        assert_eq!(defs.len(), 11);
        let validated = validate_part_slot_definitions(&defs).unwrap();
        assert_eq!(validated.len(), 11);

        let head = defs.iter().find(|d| d.key == "head").unwrap();
        assert!(!head.keywords.contains(&"头".to_string()));
        for kw in ["头部", "头模", "头皮", "头顶", "素头", "裸头", "头骨", "含泪", "泪", "潮红", "浅绯", "红晕", "頬", "まつげ", "まゆ"] {
            assert!(head.keywords.contains(&kw.to_string()), "head missing '{kw}'");
        }

        let body = defs.iter().find(|d| d.key == "body").unwrap();
        for kw in ["乳头", "肩头", "指头", "脚趾", "趾甲", "骨头", "锁骨", "躯干", "乳", "臀", "腰", "背", "腹", "局部结构", "体毛"] {
            assert!(body.keywords.contains(&kw.to_string()), "body missing '{kw}'");
        }

        let acc = defs.iter().find(|d| d.key == "accessory").unwrap();
        for kw in ["飾", "腰封", "帯"] {
            assert!(acc.keywords.contains(&kw.to_string()), "accessory missing '{kw}'");
        }

        let pmx_recipe = PmxAssemblyRecipe::default();
        assert!(pmx_recipe.include_doc_files);
        let pmx_from_empty: PmxAssemblyRecipe = serde_json::from_str("{}").unwrap();
        assert!(pmx_from_empty.include_doc_files);

        let blend_recipe = BlenderAssemblyRecipe::default();
        assert!(!blend_recipe.prune_unused_bones);
        assert_eq!(blend_recipe.prune_orphan_physics_helpers, None);
    }

    #[test]
    fn receive_synced_version_preserves_asset_kind_and_self_heals_on_replay() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let src_dir = tmp.path().join("src");
        let file_path = write_test_file(&src_dir, "hair.pmx", b"pmx-part-data");
        let blob = engine.cas().put_file(&file_path).unwrap();

        let make_payload = |version_id: &str, name: &str, asset_kind: Option<&str>| {
            SyncReceiveVersionPayload {
                character_name: "_部件库".to_string(),
                character_notes: String::new(),
                skin_name: "独立部件".to_string(),
                skin_description: String::new(),
                variant_name: name.to_string(),
                variant_work_dir: format!("part://test/{name}"),
                variant_tags: vec!["L2".to_string(), "hair".to_string(), "pmx".to_string()],
                asset_kind: asset_kind.map(str::to_string),
                thumbnail_path: None,
                version_id: version_id.to_string(),
                parent_version_id: None,
                branch_name: "main".to_string(),
                version_label: "v1".to_string(),
                message: "sync part".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                pmx_stats: None,
                created_at: None,
                files: vec![SyncVersionFilePayload {
                    rel_path: "hair.pmx".to_string(),
                    abs_source_path: String::new(),
                    role: FileRole::Pmx,
                    blake3_hash: blob.blake3_hash.clone(),
                    raw_size: blob.raw_size,
                    mtime: 0,
                }],
            }
        };

        // Case 1: initial sync directly sets asset_kind = "part"
        let r1 = engine
            .receive_synced_version(make_payload("ver-part-direct", "PartDirect", Some("part")))
            .unwrap();
        assert!(!r1.already_existed);
        let a1 = engine.get_asset(&r1.variant_id).unwrap();
        assert_eq!(a1.kind, "part");

        // Case 2: replay with asset_kind = "model" must NOT downgrade "part" -> "model"
        let r1_replay = engine
            .receive_synced_version(make_payload("ver-part-direct", "PartDirect", Some("model")))
            .unwrap();
        assert!(r1_replay.already_existed);
        assert_eq!(engine.get_asset(&r1.variant_id).unwrap().kind, "part");

        // Case 3: initial sync without asset_kind lands as "model", replay with "part" self-heals!
        let r2 = engine
            .receive_synced_version(make_payload("ver-part-heal", "PartHeal", None))
            .unwrap();
        assert!(!r2.already_existed);
        assert_eq!(engine.get_asset(&r2.variant_id).unwrap().kind, "model");

        let r2_replay = engine
            .receive_synced_version(make_payload("ver-part-heal", "PartHeal", Some("part")))
            .unwrap();
        assert!(r2_replay.already_existed);
        assert_eq!(engine.get_asset(&r2.variant_id).unwrap().kind, "part");

        // Case 4: non-replay new version with asset_kind = "model" must NOT downgrade existing "part" -> "model"
        let r1_new_ver = engine
            .receive_synced_version(make_payload("ver-part-direct-v2", "PartDirect", Some("model")))
            .unwrap();
        assert!(!r1_new_ver.already_existed);
        assert_eq!(r1_new_ver.variant_id, r1.variant_id);
        assert_eq!(engine.get_asset(&r1.variant_id).unwrap().kind, "part");

        // Case 5: invalid asset_kind is ignored and does not overwrite existing kind
        let r1_invalid = engine
            .receive_synced_version(make_payload("ver-part-direct-v3", "PartDirect", Some("bogus_kind")))
            .unwrap();
        assert!(!r1_invalid.already_existed);
        assert_eq!(engine.get_asset(&r1.variant_id).unwrap().kind, "part");
    }

    #[test]
    fn list_parts_wardrobe_surfaces_standalone_l2_parts_before_l1() {
        let tmp = TempDir::new().unwrap();
        let engine = VaultEngine::open(tmp.path().join("vault")).unwrap();
        let src_dir = tmp.path().join("src");

        // Create a character model with an L1 occurrence
        let ch = engine.db().upsert_character("Anchorage", Some(1), None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "原皮", None, None).unwrap();
        let var = engine
            .db()
            .upsert_variant(&sk.id, "AC_Base", "work/ac", None, None, None, None, None)
            .unwrap();
        let base_pmx = write_test_file(&src_dir, "base.pmx", b"base-pmx");
        let (base_ver, base_files) = engine
            .create_version(CreateVersionInput {
                variant_id: var.id.clone(),
                parent_version_id: None,
                branch_name: Some("main".to_string()),
                version_label: Some("v1".to_string()),
                message: "base".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![SnapshotFileInput {
                    rel_path: "base.pmx".to_string(),
                    abs_source_path: base_pmx.to_string_lossy().to_string(),
                    role: FileRole::Pmx,
                }],
            })
            .unwrap();
        let occ = PartOccurrenceRecord {
            id: "occ-l1-1".to_string(),
            asset_id: var.id.clone(),
            commit_id: base_ver.id.clone(),
            file_id: base_files[0].id.clone(),
            file_hash: base_files[0].blake3_hash.clone(),
            source_format: "pmx".to_string(),
            name: "AC_Skirt".to_string(),
            slot: "bottom".to_string(),
            locator_json: "{}".to_string(),
            fingerprint: "fp-l1".to_string(),
            vertex_count: 100,
            face_count: 50,
            materials: vec![],
            textures: vec![],
            bones: vec![],
            dependencies: vec![],
            confidence: 0.9,
            needs_review: false,
            warnings: vec![],
            created_at: "2026-12-25T12:00:00Z".to_string(),
        };
        engine.db().upsert_part_occurrence_preserving_bindings(&occ).unwrap();

        // Create a standalone L2 PMX part (tags provide slot + character)
        let (l2_pmx_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "安克雷奇_睡衣上装",
                "part://ac/top",
                "part_extract",
                &["L2".to_string(), "top".to_string(), "pmx".to_string(), "Anchorage".to_string()],
            )
            .unwrap();
        let part_pmx = write_test_file(&src_dir, "top.pmx", b"part-pmx");
        let (l2_pmx_ver, _) = engine
            .create_version(CreateVersionInput {
                variant_id: l2_pmx_id.clone(),
                parent_version_id: None,
                branch_name: Some("main".to_string()),
                version_label: Some("v1".to_string()),
                message: "l2 top".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![SnapshotFileInput {
                    rel_path: "top.pmx".to_string(),
                    abs_source_path: part_pmx.to_string_lossy().to_string(),
                    role: FileRole::Pmx,
                }],
            })
            .unwrap();

        // Create a standalone L2 Blend part WITHOUT slot tag (relies on slot registry keyword fallback on name)
        let (l2_blend_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "FoxHair_V2",
                "part://fox/hair",
                "part_extract",
                &[],
            )
            .unwrap();
        let part_blend = write_test_file(&src_dir, "hair.blend", b"part-blend");
        let (l2_blend_ver, _) = engine
            .create_version(CreateVersionInput {
                variant_id: l2_blend_id.clone(),
                parent_version_id: None,
                branch_name: Some("main".to_string()),
                version_label: Some("v1".to_string()),
                message: "l2 hair".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![SnapshotFileInput {
                    rel_path: "hair.blend".to_string(),
                    abs_source_path: part_blend.to_string_lossy().to_string(),
                    role: FileRole::Blend,
                }],
            })
            .unwrap();

        // Create a third standalone L2 part that IS bound via part_bindings (must NOT duplicate!)
        let (bound_part_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "BoundSkirt",
                "part://ac/skirt",
                "part_extract",
                &["L2".to_string(), "bottom".to_string(), "pmx".to_string()],
            )
            .unwrap();
        engine
            .db()
            .update_part_binding(
                &occ.id,
                UpdatePartBindingInput {
                    part_asset_id: Some(bound_part_id.clone()),
                    ..Default::default()
                },
            )
            .unwrap();

        let all = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter::default())
            .unwrap();
        // Expect 3 items: 2 standalone L2 + 1 bound L2 (the original occ upgraded to L2)
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|i| i.level == "L2"));
        assert!(all.iter().any(|i| i.part_asset_id.as_deref() == Some(l2_pmx_id.as_str())
            && i.part_commit_id.as_deref() == Some(l2_pmx_ver.id.as_str())
            && i.slot == "top"
            && i.source_format == "pmx"
            && i.character_name.as_deref() == Some("Anchorage")));
        assert!(all.iter().any(|i| i.part_asset_id.as_deref() == Some(l2_blend_id.as_str())
            && i.part_commit_id.as_deref() == Some(l2_blend_ver.id.as_str())
            && i.slot == "hair"
            && i.source_format == "blend"));
        // Bound part appears only once
        assert_eq!(
            all.iter()
                .filter(|i| i.part_asset_id.as_deref() == Some(bound_part_id.as_str()))
                .count(),
            1
        );

        // Add an unbound L1 occurrence with newer timestamp; L2 MUST still sort ahead of L1!
        let occ_l1_new = PartOccurrenceRecord {
            id: "occ-l1-newer".to_string(),
            name: "NewShoes".to_string(),
            slot: "shoes".to_string(),
            fingerprint: "fp-l1-new".to_string(),
            created_at: "2099-01-01T00:00:00Z".to_string(),
            ..occ.clone()
        };
        engine
            .db()
            .upsert_part_occurrence_preserving_bindings(&occ_l1_new)
            .unwrap();

        let with_l1 = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter::default())
            .unwrap();
        assert_eq!(with_l1.len(), 4);
        assert_eq!(with_l1.last().unwrap().level, "L1");
        assert_eq!(with_l1.last().unwrap().id, "occ-l1-newer");
        assert!(with_l1[..3].iter().all(|i| i.level == "L2"));

        // Filters work across standalone L2 parts
        let blend_only = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter {
                format_filter: Some("blend"),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(blend_only.len(), 1);
        assert_eq!(blend_only[0].part_asset_id.as_deref(), Some(l2_blend_id.as_str()));

        let char_filtered = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter {
                character_filter: Some("anchorage"),
                level_filter: Some("L2"),
                slot_filter: Some("top"),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(char_filtered.len(), 1);
        assert_eq!(char_filtered[0].part_asset_id.as_deref(), Some(l2_pmx_id.as_str()));

        let q_filtered = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter {
                query: Some("foxhair"),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(q_filtered.len(), 1);
        assert_eq!(q_filtered[0].slot, "hair");

        let l1_only = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter {
                level_filter: Some("L1"),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(l1_only.len(), 1);
        assert_eq!(l1_only[0].level, "L1");

        // Limit & offset apply AFTER L2-before-L1 sort
        let page = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter {
                limit: Some(2),
                offset: Some(2),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].level, "L2");
        assert_eq!(page[1].level, "L1");

        // NON-BLOCKING-4:
        // (a) 0-commit standalone part asset must be skipped (never emits commit_id: "")
        let (_zero_commit_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "EmptyPartNoCommit",
                "part://empty/0",
                "part_extract",
                &["L2".to_string(), "hair".to_string()],
            )
            .unwrap();
        let after_empty = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter {
                query: Some("emptypartnocommit"),
                ..Default::default()
            })
            .unwrap();
        assert!(after_empty.is_empty(), "0-commit standalone part must be skipped");

        // (b) `slot:<key>` prefix stripped for slot inference, and `adaptation`/`from:*`/`slot:*` excluded from character_name
        let mut custom_slots = engine.db().get_part_slot_registry().unwrap();
        custom_slots.push(PartSlotDefinition {
            key: "eyemask".to_string(),
            label: "眼罩".to_string(),
            role: PartSlotRole::Multi,
            keywords: vec!["eyemask".to_string(), "眼罩".to_string()],
            default_draw_order: 72,
            builtin: false,
        });
        engine.db().save_part_slot_registry(&custom_slots).unwrap();

        let (prefixed_id, _) = engine
            .db()
            .upsert_standalone_asset(
                "part",
                "MysteryItem",
                "part://adapt/eyemask",
                "part_extract",
                &[
                    "adaptation".to_string(),
                    "from:Anchorage".to_string(),
                    "slot:eyemask".to_string(),
                ],
            )
            .unwrap();
        engine
            .create_version(CreateVersionInput {
                variant_id: prefixed_id.clone(),
                parent_version_id: None,
                branch_name: Some("main".to_string()),
                version_label: Some("v1".to_string()),
                message: "prefixed slot tag".to_string(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                files: vec![SnapshotFileInput {
                    rel_path: "mask.pmx".to_string(),
                    abs_source_path: part_pmx.to_string_lossy().to_string(),
                    role: FileRole::Pmx,
                }],
            })
            .unwrap();
        let prefixed_items = engine
            .db()
            .list_parts_wardrobe_filtered(&PartWardrobeFilter {
                asset_id: Some(&prefixed_id),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(prefixed_items.len(), 1);
        assert_eq!(prefixed_items[0].slot, "eyemask");
        assert_eq!(prefixed_items[0].character_name, None);
    }
}
