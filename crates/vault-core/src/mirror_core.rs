use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{
    AssetRecord, BlobPreviewGlbRecord, BranchCompositionRecord, Character, CommitSyncState,
    FileRole, LayoutKind, PartSlotDefinition, PmxQuickStats, RefKind, RefRecord,
    ReferenceMetaRecord, Skin, SourceType, Variant, Version, VersionFile,
};
use crate::skills_hub::SkillManifestEntry;
use crate::v2_engine::validate_ref_name;
use crate::versioning::{normalize_rel_path, DEFAULT_BRANCH};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub const EDGE_MIRROR_CONFIG_KEY: &str = "edge_mirror_config";
pub const EDGE_MIRROR_STATE_KEY: &str = "edge_mirror_state";
pub const EDGE_MIRROR_PREFS_KEY: &str = "edge_mirror_prefs";

// -----------------------------------------------------------------------------
// Edge Mirror & Placeholder Models (camelCase JSON, snake_case enums)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeMirrorMode {
    #[default]
    Standalone,
    Primary,
    EdgeMirror,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorPinTarget {
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSyncTarget {
    pub scope: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeMirrorConfig {
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub node_name: String,
    #[serde(default)]
    pub mode: EdgeMirrorMode,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub remote_url: String,
    #[serde(default)]
    pub remote_token: String,
    #[serde(default)]
    pub sync_interval_mins: u32,
    #[serde(default)]
    pub max_cache_bytes: u64,
    #[serde(default)]
    pub auto_hydrate_on_demand: bool,
    #[serde(default = "default_true")]
    pub sync_skills: bool,
    #[serde(default = "default_true")]
    pub sync_thumbnails: bool,
    #[serde(default = "default_true")]
    pub sync_glb_previews: bool,
    #[serde(default = "default_true")]
    pub sync_references: bool,
    #[serde(default)]
    pub pinned_asset_ids: Vec<String>,
    #[serde(default)]
    pub pinned_branches: Vec<String>,
}

impl Default for EdgeMirrorConfig {
    fn default() -> Self {
        Self {
            node_id: String::new(),
            node_name: "vault-node".to_string(),
            mode: EdgeMirrorMode::Standalone,
            enabled: false,
            remote_url: String::new(),
            remote_token: String::new(),
            sync_interval_mins: 0,
            max_cache_bytes: 0,
            auto_hydrate_on_demand: false,
            sync_skills: true,
            sync_thumbnails: true,
            sync_glb_previews: true,
            sync_references: true,
            pinned_asset_ids: Vec::new(),
            pinned_branches: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorSkillSyncSummary {
    pub total_skills: u64,
    pub last_pushed: u64,
    pub last_pulled: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorLogEntry {
    pub timestamp: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeMirrorState {
    #[serde(default)]
    pub last_sync_at: Option<String>,
    #[serde(default)]
    pub last_sync_ok: Option<bool>,
    #[serde(default)]
    pub last_sync_error: Option<String>,
    #[serde(default)]
    pub next_sync_at: Option<String>,
    #[serde(default)]
    pub last_catalog_delta_at: Option<String>,
    #[serde(default)]
    pub skill_sync_summary: MirrorSkillSyncSummary,
    #[serde(default)]
    pub recent_log: Vec<MirrorLogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingCommitChunkRef {
    pub ordinal: u32,
    pub offset: u64,
    pub chunk_hash: String,
    pub raw_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingCommitFileRecord {
    pub commit_id: String,
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub file_role: FileRole,
    pub layout: LayoutKind,
    pub chunks: Vec<PendingCommitChunkRef>,
    pub uploaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceholderFileInput {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    #[serde(default = "default_other_role")]
    pub role: FileRole,
    #[serde(default = "default_whole_blob_layout")]
    pub layout: LayoutKind,
    #[serde(default)]
    pub chunks: Vec<PendingCommitChunkRef>,
}

fn default_other_role() -> FileRole {
    FileRole::Other
}

fn default_whole_blob_layout() -> LayoutKind {
    LayoutKind::WholeBlob
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePlaceholderCommitInput {
    pub commit_id: String,
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub variant_id: Option<String>,
    pub character_name: String,
    #[serde(default)]
    pub skin_name: Option<String>,
    #[serde(default)]
    pub variant_name: Option<String>,
    #[serde(default)]
    pub variant_work_dir: Option<String>,
    #[serde(default)]
    pub asset_kind: Option<String>,
    #[serde(default)]
    pub variant_tags: Vec<String>,
    #[serde(default = "default_branch_name")]
    pub branch_name: String,
    #[serde(default)]
    pub expected_head_id: Option<String>,
    #[serde(default)]
    pub parent_commit_ids: Vec<String>,
    pub version_label: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub is_release: bool,
    #[serde(default)]
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub pmx_stats: Option<PmxQuickStats>,
    #[serde(default)]
    pub origin_node_id: String,
    #[serde(default)]
    pub origin_node_name: String,
    #[serde(default = "default_true")]
    pub advance_branch_ref: bool,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub files: Vec<PlaceholderFileInput>,
}

fn default_branch_name() -> String {
    DEFAULT_BRANCH.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePlaceholderCommitResult {
    pub commit_id: String,
    pub asset_id: String,
    pub variant_id: String,
    pub branch_name: String,
    pub sync_state: CommitSyncState,
    pub missing_blobs: Vec<String>,
    pub missing_chunks: Vec<String>,
    pub uploaded_files: u64,
    pub total_files: u64,
    pub uploaded_bytes: u64,
    pub total_bytes: u64,
    pub existed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceholderProgressUpdate {
    #[serde(default)]
    pub uploaded_files: Option<u64>,
    #[serde(default)]
    pub uploaded_bytes: Option<u64>,
    #[serde(default)]
    pub uploaded_paths: Vec<String>,
    #[serde(default)]
    pub status_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceholderProgressResult {
    pub commit_id: String,
    pub sync_state: CommitSyncState,
    pub uploaded_files: u64,
    pub total_files: u64,
    pub uploaded_bytes: u64,
    pub total_bytes: u64,
    pub sync_updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelPlaceholderResult {
    pub deleted: bool,
    pub commit_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_head_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceholderCommitSummary {
    pub commit_id: String,
    pub asset_id: String,
    pub variant_id: String,
    pub character_name: String,
    pub skin_name: String,
    pub variant_name: String,
    pub branch_name: String,
    pub version_label: String,
    pub sync_state: CommitSyncState,
    pub origin_node_id: String,
    pub origin_node_name: String,
    pub uploaded_files: u64,
    pub total_files: u64,
    pub uploaded_bytes: u64,
    pub total_bytes: u64,
    pub sync_updated_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStubCommitInput {
    pub commit_id: String,
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub variant_id: Option<String>,
    pub character_name: String,
    #[serde(default)]
    pub skin_name: String,
    #[serde(default)]
    pub variant_name: String,
    #[serde(default)]
    pub variant_work_dir: String,
    #[serde(default)]
    pub asset_kind: Option<String>,
    #[serde(default)]
    pub variant_tags: Vec<String>,
    #[serde(default = "default_branch_name")]
    pub branch_name: String,
    #[serde(default)]
    pub parent_commit_ids: Vec<String>,
    pub version_label: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub is_release: bool,
    #[serde(default = "default_snapshot_source")]
    pub source_type: SourceType,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub pmx_stats: Option<PmxQuickStats>,
    #[serde(default)]
    pub origin_node_id: String,
    #[serde(default)]
    pub origin_node_name: String,
    #[serde(default)]
    pub advance_branch_ref: bool,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub files: Vec<PlaceholderFileInput>,
}

fn default_snapshot_source() -> SourceType {
    SourceType::Snapshot
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobLruEntry {
    pub blake3_hash: String,
    pub last_accessed_at: String,
    pub pinned: bool,
    pub raw_size: u64,
    pub stored_size: u64,
    pub layout_kind: LayoutKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogDeltaSummary {
    pub server_node_id: String,
    pub server_node_name: String,
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    pub characters: Vec<Character>,
    pub skins: Vec<Skin>,
    pub variants: Vec<Variant>,
    pub assets: Vec<AssetRecord>,
    pub versions: Vec<Version>,
    pub refs: Vec<RefRecord>,
    pub pending_files_by_commit: HashMap<String, Vec<PendingCommitFileRecord>>,
    pub branch_compositions: Vec<BranchCompositionRecord>,
    pub part_slots: Vec<PartSlotDefinition>,
    pub preview_glbs: Vec<BlobPreviewGlbRecord>,
    #[serde(default)]
    pub reference_metas: Vec<ReferenceMetaRecord>,
    pub skill_manifest: Vec<SkillManifestEntry>,
    #[serde(default, rename = "deletedVariantIds")]
    pub deleted_variant_ids: Vec<String>,
    #[serde(default, rename = "deletedCommitIds")]
    pub deleted_commit_ids: Vec<String>,
}

// -----------------------------------------------------------------------------
// VaultDb Edge Mirror & Placeholder Operations
// -----------------------------------------------------------------------------

impl VaultDb {
    pub fn get_edge_mirror_config(&self) -> VaultResult<EdgeMirrorConfig> {
        if let Some(raw) = self.get_setting(Self::EDGE_MIRROR_CONFIG_SETTING_KEY)? {
            if let Ok(mut cfg) = serde_json::from_str::<EdgeMirrorConfig>(&raw) {
                if cfg.node_id.trim().is_empty() {
                    cfg.node_id = Uuid::new_v4().to_string();
                    let _ = self.save_edge_mirror_config(&cfg);
                }
                return Ok(cfg);
            }
        }
        let cfg = EdgeMirrorConfig {
            node_id: Uuid::new_v4().to_string(),
            ..EdgeMirrorConfig::default()
        };
        let _ = self.save_edge_mirror_config(&cfg);
        Ok(cfg)
    }

    pub fn save_edge_mirror_config(&self, config: &EdgeMirrorConfig) -> VaultResult<EdgeMirrorConfig> {
        let mut normalized = config.clone();
        if normalized.node_id.trim().is_empty() {
            normalized.node_id = Uuid::new_v4().to_string();
        }
        normalized.node_name = normalized.node_name.trim().to_string();
        normalized.remote_url = normalized.remote_url.trim().trim_end_matches('/').to_string();
        let json = serde_json::to_string(&normalized)?;
        self.set_setting(Self::EDGE_MIRROR_CONFIG_SETTING_KEY, &json)?;
        Ok(normalized)
    }

    pub fn get_edge_mirror_state(&self) -> VaultResult<EdgeMirrorState> {
        if let Some(raw) = self.get_setting(Self::EDGE_MIRROR_STATE_SETTING_KEY)? {
            if let Ok(state) = serde_json::from_str::<EdgeMirrorState>(&raw) {
                return Ok(state);
            }
        }
        Ok(EdgeMirrorState::default())
    }

    pub fn save_edge_mirror_state(&self, state: &EdgeMirrorState) -> VaultResult<EdgeMirrorState> {
        let mut trimmed = state.clone();
        if trimmed.recent_log.len() > 200 {
            let keep_from = trimmed.recent_log.len() - 200;
            trimmed.recent_log = trimmed.recent_log.split_off(keep_from);
        }
        let json = serde_json::to_string(&trimmed)?;
        self.set_setting(Self::EDGE_MIRROR_STATE_SETTING_KEY, &json)?;
        Ok(trimmed)
    }

    /// Creates or updates a placeholder commit while checking CAS presence for declared files/chunks.
    pub fn create_placeholder_commit(
        &self,
        cas: &CasStore,
        input: CreatePlaceholderCommitInput,
    ) -> VaultResult<CreatePlaceholderCommitResult> {
        let commit_id = input.commit_id.trim().to_string();
        if commit_id.is_empty() {
            return Err(VaultError::InvalidArgument(
                "commitId is required for placeholder commit".to_string(),
            ));
        }
        let branch_name = if input.branch_name.trim().is_empty() {
            DEFAULT_BRANCH.to_string()
        } else {
            validate_ref_name(&input.branch_name)?
        };

        // If already exists, return its current status (idempotent) unless already complete
        if let Ok(existing) = self.get_version(&commit_id) {
            let asset_id = self
                .get_asset_id_by_variant(&existing.variant_id)?
                .unwrap_or_else(|| existing.variant_id.clone());
            if existing.sync_state == CommitSyncState::Complete {
                return Ok(CreatePlaceholderCommitResult {
                    commit_id: existing.id,
                    asset_id,
                    variant_id: existing.variant_id,
                    branch_name: existing.branch_name,
                    sync_state: CommitSyncState::Complete,
                    missing_blobs: Vec::new(),
                    missing_chunks: Vec::new(),
                    uploaded_files: existing.file_count,
                    total_files: existing.file_count,
                    uploaded_bytes: existing.total_raw_size,
                    total_bytes: existing.total_raw_size,
                    existed: true,
                });
            }
            let (missing_blobs, missing_chunks, uploaded_files, uploaded_bytes) =
                self.recompute_placeholder_cas_presence(cas, &existing.id)?;
            return Ok(CreatePlaceholderCommitResult {
                commit_id: existing.id,
                asset_id,
                variant_id: existing.variant_id,
                branch_name: existing.branch_name,
                sync_state: existing.sync_state,
                missing_blobs,
                missing_chunks,
                uploaded_files,
                total_files: existing.total_files,
                uploaded_bytes,
                total_bytes: existing.total_bytes,
                existed: true,
            });
        }

        // Resolve/create character, skin, variant, and asset
        let (asset_id, variant_id) = self.ensure_asset_for_sync_stub(
            input.asset_id.as_deref(),
            input.variant_id.as_deref(),
            &input.character_name,
            input.skin_name.as_deref().unwrap_or("默认"),
            input.variant_name.as_deref().unwrap_or("主版本"),
            input.variant_work_dir.as_deref().unwrap_or(""),
            input.asset_kind.as_deref(),
            &input.variant_tags,
        )?;

        // Optimistic branch HEAD check
        if let Some(ref exp_head) = input.expected_head_id {
            let actual_head = self
                .get_ref(&asset_id, RefKind::Branch, &branch_name)?
                .map(|r| r.target_version_id);
            let exp_clean = exp_head.trim();
            let expected_opt = if exp_clean.is_empty() {
                None
            } else {
                Some(exp_clean.to_string())
            };
            if actual_head != expected_opt {
                return Err(VaultError::HeadMoved {
                    expected_head_id: expected_opt,
                    actual_head_id: actual_head,
                });
            }
        }

        let now = Utc::now().to_rfc3339();
        let created_at = input
            .created_at
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| now.clone());

        // Inspect CAS presence for each file/chunk
        let mut missing_blobs: Vec<String> = Vec::new();
        let mut missing_chunks: Vec<String> = Vec::new();
        let mut seen_missing_blobs: HashSet<String> = HashSet::new();
        let mut seen_missing_chunks: HashSet<String> = HashSet::new();
        let mut uploaded_files: u64 = 0;
        let mut uploaded_bytes: u64 = 0;
        let mut total_bytes: u64 = 0;

        struct PreparedPending {
            rel_path: String,
            blake3_hash: String,
            raw_size: u64,
            file_role: FileRole,
            layout: LayoutKind,
            chunks_json: String,
            uploaded: bool,
        }

        let mut prepared = Vec::with_capacity(input.files.len());
        for f in input.files {
            let rel_path = normalize_rel_path(&f.rel_path)?;
            let hash = f.blake3_hash.trim().to_ascii_lowercase();
            total_bytes += f.raw_size;

            let file_present = match f.layout {
                LayoutKind::WholeBlob => {
                    let ok = !hash.is_empty() && cas.locate_existing_blob(&hash)?.is_some();
                    if !ok && !hash.is_empty() && seen_missing_blobs.insert(hash.clone()) {
                        missing_blobs.push(hash.clone());
                    }
                    ok
                }
                LayoutKind::Chunked => {
                    let mut all_ok = !f.chunks.is_empty();
                    for c in &f.chunks {
                        let ch = c.chunk_hash.trim().to_ascii_lowercase();
                        if ch.is_empty() || cas.locate_existing_chunk(&ch)?.is_none() {
                            all_ok = false;
                            if !ch.is_empty() && seen_missing_chunks.insert(ch.clone()) {
                                missing_chunks.push(ch);
                            }
                        }
                    }
                    all_ok
                }
            };

            if file_present {
                uploaded_files += 1;
                uploaded_bytes += f.raw_size;
            }
            let chunks_json = serde_json::to_string(&f.chunks)?;
            prepared.push(PreparedPending {
                rel_path,
                blake3_hash: hash,
                raw_size: f.raw_size,
                file_role: f.role,
                layout: f.layout,
                chunks_json,
                uploaded: file_present,
            });
        }

        let total_files = prepared.len() as u64;
        let sync_state = if uploaded_files > 0 && uploaded_files < total_files {
            CommitSyncState::Uploading
        } else {
            CommitSyncState::Placeholder
        };
        let parent_version_id = input.parent_commit_ids.first().cloned();

        let version = Version {
            id: commit_id.clone(),
            variant_id: variant_id.clone(),
            parent_version_id: parent_version_id.clone(),
            branch_name: branch_name.clone(),
            version_label: input.version_label,
            message: input.message,
            is_release: input.is_release,
            source_type: SourceType::Snapshot,
            source_ref: Some(format!("placeholder:{}", input.origin_node_id)),
            thumbnail_path: input.thumbnail_path,
            total_raw_size: total_bytes,
            total_stored_size: 0,
            file_count: total_files,
            pmx_stats: input.pmx_stats,
            created_at,
            sync_state,
            origin_node_id: input.origin_node_id,
            origin_node_name: input.origin_node_name,
            uploaded_files,
            total_files,
            uploaded_bytes,
            total_bytes,
            sync_updated_at: now,
        };

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            self.insert_version(&version)?;
            if !input.parent_commit_ids.is_empty() {
                self.insert_commit_parents(&commit_id, &input.parent_commit_ids)?;
            }
            for pf in &prepared {
                conn.execute(
                    "INSERT INTO pending_commit_files (
                        commit_id, rel_path, blake3_hash, raw_size, file_role, layout, chunks_json, uploaded
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        commit_id,
                        pf.rel_path,
                        pf.blake3_hash,
                        pf.raw_size as i64,
                        pf.file_role.as_str(),
                        pf.layout.as_str(),
                        pf.chunks_json,
                        if pf.uploaded { 1 } else { 0 },
                    ],
                )?;
            }
            if input.advance_branch_ref {
                let _ = self.advance_branch_ref(
                    &asset_id,
                    &branch_name,
                    &commit_id,
                    "placeholder_register",
                )?;
            }
            Ok(())
        })();
        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        Ok(CreatePlaceholderCommitResult {
            commit_id,
            asset_id,
            variant_id,
            branch_name,
            sync_state,
            missing_blobs,
            missing_chunks,
            uploaded_files,
            total_files,
            uploaded_bytes,
            total_bytes,
            existed: false,
        })
    }

    pub fn update_placeholder_progress(
        &self,
        commit_id: &str,
        update: PlaceholderProgressUpdate,
    ) -> VaultResult<PlaceholderProgressResult> {
        let ver = self.get_version(commit_id)?;
        if ver.sync_state == CommitSyncState::Complete {
            return Ok(PlaceholderProgressResult {
                commit_id: ver.id,
                sync_state: ver.sync_state,
                uploaded_files: ver.uploaded_files,
                total_files: ver.total_files,
                uploaded_bytes: ver.uploaded_bytes,
                total_bytes: ver.total_bytes,
                sync_updated_at: ver.sync_updated_at,
            });
        }

        let now = Utc::now().to_rfc3339();
        let conn = self.connection();
        for p in &update.uploaded_paths {
            if let Ok(clean) = normalize_rel_path(p) {
                conn.execute(
                    "UPDATE pending_commit_files SET uploaded = 1 WHERE commit_id = ?1 AND rel_path = ?2",
                    params![commit_id, clean],
                )?;
            }
        }

        let (counted_files, counted_bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(raw_size), 0)
             FROM pending_commit_files WHERE commit_id = ?1 AND uploaded != 0",
            params![commit_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        let new_uploaded_files = update
            .uploaded_files
            .unwrap_or(counted_files.max(0) as u64)
            .min(ver.total_files.max(counted_files.max(0) as u64));
        let new_uploaded_bytes = update
            .uploaded_bytes
            .unwrap_or(counted_bytes.max(0) as u64)
            .min(ver.total_bytes.max(counted_bytes.max(0) as u64));

        conn.execute(
            "UPDATE versions
             SET sync_state = 'uploading',
                 uploaded_files = ?1,
                 uploaded_bytes = ?2,
                 sync_updated_at = ?3
             WHERE id = ?4",
            params![
                new_uploaded_files as i64,
                new_uploaded_bytes as i64,
                now,
                commit_id
            ],
        )?;

        Ok(PlaceholderProgressResult {
            commit_id: commit_id.to_string(),
            sync_state: CommitSyncState::Uploading,
            uploaded_files: new_uploaded_files,
            total_files: ver.total_files,
            uploaded_bytes: new_uploaded_bytes,
            total_bytes: ver.total_bytes,
            sync_updated_at: now,
        })
    }

    /// Deletes an uncompleted placeholder/uploading commit and restores the branch ref to its parent if applicable.
    pub fn cancel_placeholder_commit(&self, commit_id: &str) -> VaultResult<CancelPlaceholderResult> {
        let ver = self.get_version(commit_id)?;
        if ver.sync_state == CommitSyncState::Complete {
            return Err(VaultError::Conflict(format!(
                "Cannot cancel completed commit: {commit_id}"
            )));
        }

        let asset_id = self.get_asset_id_by_variant(&ver.variant_id)?;
        let parent_id = self
            .list_commit_parents(commit_id)?
            .into_iter()
            .next()
            .or_else(|| ver.parent_version_id.clone());

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let mut restored_head_id = None;
        let tx_res: VaultResult<()> = (|| {
            if let Some(ref aid) = asset_id {
                let mut stmt = conn.prepare(
                    "SELECT id, kind, name FROM refs WHERE asset_id = ?1 AND target_version_id = ?2",
                )?;
                let refs_pointing: Vec<(String, String, String)> = stmt
                    .query_map(params![aid, commit_id], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })?
                    .collect::<Result<_, _>>()?;
                drop(stmt);

                for (ref_id, kind_str, name) in refs_pointing {
                    if let Some(ref pid) = parent_id {
                        conn.execute(
                            "UPDATE refs SET target_version_id = ?1, generation = generation + 1, updated_at = ?2 WHERE id = ?3",
                            params![pid, Utc::now().to_rfc3339(), ref_id],
                        )?;
                        if kind_str == "branch" && name == ver.branch_name {
                            restored_head_id = Some(pid.clone());
                        }
                    } else {
                        conn.execute("DELETE FROM refs WHERE id = ?1", params![ref_id])?;
                    }
                }
            }

            conn.execute(
                "UPDATE variants SET active_version_id = ?1 WHERE id = ?2 AND active_version_id = ?3",
                params![parent_id, ver.variant_id, commit_id],
            )?;
            conn.execute("DELETE FROM pending_commit_files WHERE commit_id = ?1", params![commit_id])?;
            conn.execute("DELETE FROM versions WHERE id = ?1", params![commit_id])?;
            Ok(())
        })();
        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        Ok(CancelPlaceholderResult {
            deleted: true,
            commit_id: commit_id.to_string(),
            restored_head_id,
        })
    }

    /// Promotes a `placeholder` / `uploading` commit to `complete`, populating `version_files`
    /// from `pending_commit_files` if not already inserted, and clearing pending rows.
    pub fn promote_placeholder_commit(&self, commit_id: &str) -> VaultResult<Version> {
        self.promote_pending_commit_internal(commit_id)
    }

    /// Promotes a `remote_stub` commit to `complete` once all blobs/chunks are materialized locally.
    pub fn promote_remote_stub_commit(&self, commit_id: &str) -> VaultResult<Version> {
        self.promote_pending_commit_internal(commit_id)
    }

    fn promote_pending_commit_internal(&self, commit_id: &str) -> VaultResult<Version> {
        let ver = self.get_version(commit_id)?;
        let pending = self.list_pending_commit_files(commit_id)?;
        let existing_files = self.list_version_files(commit_id)?;
        let now = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let (file_count, total_raw, total_stored): (u64, u64, u64) =
                if !existing_files.is_empty() {
                    (
                        existing_files.len() as u64,
                        existing_files.iter().map(|f| f.raw_size).sum(),
                        existing_files.iter().map(|f| f.stored_size).sum(),
                    )
                } else {
                    let mut raw_sum = 0u64;
                    let mut stored_sum = 0u64;
                    for pf in &pending {
                        let stored_sz: u64 = match pf.layout {
                            LayoutKind::WholeBlob => {
                                if let Some(b) = self.get_blob(&pf.blake3_hash)? {
                                    b.stored_size
                                } else {
                                    return Err(VaultError::Conflict(format!(
                                        "Cannot promote commit {commit_id}: missing blob metadata for {}",
                                        pf.blake3_hash
                                    )));
                                }
                            }
                            LayoutKind::Chunked => {
                                let mut c_sum = 0u64;
                                for c in &pf.chunks {
                                    if let Some(cr) = self.get_chunk(&c.chunk_hash)? {
                                        c_sum += cr.stored_size;
                                    } else {
                                        return Err(VaultError::Conflict(format!(
                                            "Cannot promote commit {commit_id}: missing chunk metadata for {}",
                                            c.chunk_hash
                                        )));
                                    }
                                }
                                conn.execute(
                                    "INSERT OR IGNORE INTO blobs (blake3_hash, raw_size, stored_size, compression, ref_count, created_at)
                                     VALUES (?1, ?2, 0, 'chunked', 0, ?3)",
                                    params![pf.blake3_hash, pf.raw_size as i64, now],
                                )?;
                                conn.execute(
                                    "INSERT OR REPLACE INTO file_layouts (file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at)
                                     VALUES (?1, ?2, 'chunked', NULL, 'fastcdc-v1', ?3)",
                                    params![pf.blake3_hash, pf.raw_size as i64, now],
                                )?;
                                for c in &pf.chunks {
                                    conn.execute(
                                        "INSERT OR IGNORE INTO file_chunks (file_hash, ordinal, offset, chunk_hash, raw_size)
                                         VALUES (?1, ?2, ?3, ?4, ?5)",
                                        params![
                                            pf.blake3_hash,
                                            c.ordinal as i64,
                                            c.offset as i64,
                                            c.chunk_hash,
                                            c.raw_size as i64
                                        ],
                                    )?;
                                }
                                c_sum
                            }
                        };
                        let vf = VersionFile {
                            id: Uuid::new_v4().to_string(),
                            version_id: commit_id.to_string(),
                            rel_path: pf.rel_path.clone(),
                            abs_source_path: String::new(),
                            role: pf.file_role,
                            blake3_hash: pf.blake3_hash.clone(),
                            raw_size: pf.raw_size,
                            stored_size: stored_sz,
                            mtime: 0,
                        };
                        self.insert_version_file(&vf)?;
                        raw_sum += pf.raw_size;
                        stored_sum += stored_sz;
                    }
                    (pending.len() as u64, raw_sum, stored_sum)
                };

            conn.execute(
                "DELETE FROM pending_commit_files WHERE commit_id = ?1",
                params![commit_id],
            )?;
            conn.execute(
                "UPDATE versions
                 SET sync_state = 'complete',
                     total_raw_size = ?1,
                     total_stored_size = ?2,
                     file_count = ?3,
                     uploaded_files = ?3,
                     total_files = ?3,
                     uploaded_bytes = ?1,
                     total_bytes = ?1,
                     sync_updated_at = ?4
                 WHERE id = ?5",
                params![
                    total_raw as i64,
                    total_stored as i64,
                    file_count as i64,
                    now,
                    commit_id
                ],
            )?;
            conn.execute(
                "UPDATE variants
                 SET active_version_id = CASE
                        WHEN active_version_id IS NULL OR active_version_id = '' THEN ?1
                        ELSE active_version_id
                     END,
                     updated_at = ?2
                 WHERE id = ?3",
                params![commit_id, now, ver.variant_id],
            )?;
            Ok(())
        })();
        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        let _ = self.recompute_blob_ref_counts();
        let _ = self.recompute_chunk_ref_counts();
        self.get_version(commit_id)
    }

    pub fn list_placeholder_commits(&self) -> VaultResult<Vec<PlaceholderCommitSummary>> {
        let mut stmt = self.connection().prepare(
            "SELECT v.id, COALESCE(a.id, v.variant_id), v.variant_id,
                    c.name, s.name, var.name, v.branch_name, v.version_label,
                    v.sync_state, v.origin_node_id, v.origin_node_name,
                    v.uploaded_files, v.total_files, v.uploaded_bytes, v.total_bytes,
                    v.sync_updated_at, v.created_at
             FROM versions v
             JOIN variants var ON var.id = v.variant_id
             JOIN skins s ON s.id = var.skin_id
             JOIN characters c ON c.id = s.character_id
             LEFT JOIN assets a ON a.legacy_variant_id = v.variant_id
             WHERE v.sync_state IN ('placeholder', 'uploading')
             ORDER BY v.sync_updated_at DESC, v.created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let st_str: String = row.get(8)?;
            Ok(PlaceholderCommitSummary {
                commit_id: row.get(0)?,
                asset_id: row.get(1)?,
                variant_id: row.get(2)?,
                character_name: row.get(3)?,
                skin_name: row.get(4)?,
                variant_name: row.get(5)?,
                branch_name: row.get(6)?,
                version_label: row.get(7)?,
                sync_state: CommitSyncState::from_db_str(&st_str),
                origin_node_id: row.get(9)?,
                origin_node_name: row.get(10)?,
                uploaded_files: row.get::<_, i64>(11)?.max(0) as u64,
                total_files: row.get::<_, i64>(12)?.max(0) as u64,
                uploaded_bytes: row.get::<_, i64>(13)?.max(0) as u64,
                total_bytes: row.get::<_, i64>(14)?.max(0) as u64,
                sync_updated_at: row.get(15)?,
                created_at: row.get(16)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_pending_commit_files(
        &self,
        commit_id: &str,
    ) -> VaultResult<Vec<PendingCommitFileRecord>> {
        let mut stmt = self.connection().prepare(
            "SELECT commit_id, rel_path, blake3_hash, raw_size, file_role, layout, chunks_json, uploaded
             FROM pending_commit_files WHERE commit_id = ?1 ORDER BY rel_path ASC",
        )?;
        let rows = stmt.query_map(params![commit_id], map_pending_commit_file)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn find_pending_commit_for_blob(
        &self,
        blake3_hash: &str,
    ) -> VaultResult<Option<(Version, PendingCommitFileRecord)>> {
        let hash = blake3_hash.trim().to_ascii_lowercase();
        let found: Option<PendingCommitFileRecord> = self
            .connection()
            .query_row(
                "SELECT pcf.commit_id, pcf.rel_path, pcf.blake3_hash, pcf.raw_size,
                        pcf.file_role, pcf.layout, pcf.chunks_json, pcf.uploaded
                 FROM pending_commit_files pcf
                 JOIN versions v ON v.id = pcf.commit_id
                 WHERE pcf.blake3_hash = ?1 AND v.sync_state != 'complete'
                 ORDER BY v.sync_updated_at DESC
                 LIMIT 1",
                params![hash],
                map_pending_commit_file,
            )
            .optional()?;
        if let Some(pcf) = found {
            let ver = self.get_version(&pcf.commit_id)?;
            Ok(Some((ver, pcf)))
        } else {
            Ok(None)
        }
    }

    pub fn create_or_update_remote_stub_commit(
        &self,
        input: RemoteStubCommitInput,
    ) -> VaultResult<Version> {
        let commit_id = input.commit_id.trim().to_string();
        if commit_id.is_empty() {
            return Err(VaultError::InvalidArgument(
                "commitId is required for remote stub commit".to_string(),
            ));
        }
        let branch_name = if input.branch_name.trim().is_empty() {
            DEFAULT_BRANCH.to_string()
        } else {
            input.branch_name.trim().to_string()
        };

        let (asset_id, variant_id) = self.ensure_asset_for_sync_stub(
            input.asset_id.as_deref(),
            input.variant_id.as_deref(),
            &input.character_name,
            if input.skin_name.trim().is_empty() {
                "默认"
            } else {
                &input.skin_name
            },
            if input.variant_name.trim().is_empty() {
                "主版本"
            } else {
                &input.variant_name
            },
            &input.variant_work_dir,
            input.asset_kind.as_deref(),
            &input.variant_tags,
        )?;
        self.clear_deletion_tombstone("variant", &variant_id)?;
        self.clear_deletion_tombstone("commit", &commit_id)?;

        let now = Utc::now().to_rfc3339();
        let created_at = input
            .created_at
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| now.clone());

        // Never downgrade a local complete commit to remote_stub!
        if let Ok(existing) = self.get_version(&commit_id) {
            if existing.sync_state == CommitSyncState::Complete {
                return Ok(existing);
            }
            let total_bytes: u64 = input.files.iter().map(|f| f.raw_size).sum();
            let total_files = input.files.len() as u64;
            let conn = self.connection();
            conn.execute_batch("BEGIN IMMEDIATE")?;
            let tx_res: VaultResult<()> = (|| {
                conn.execute(
                    "UPDATE versions
                     SET version_label = ?1, message = ?2, is_release = ?3,
                         thumbnail_path = COALESCE(?4, thumbnail_path),
                         origin_node_id = ?5, origin_node_name = ?6,
                         total_raw_size = ?7, file_count = ?8,
                         total_files = ?8, total_bytes = ?7,
                         sync_state = 'remote_stub', sync_updated_at = ?9
                     WHERE id = ?10",
                    params![
                        input.version_label,
                        input.message,
                        if input.is_release { 1 } else { 0 },
                        input.thumbnail_path,
                        input.origin_node_id,
                        input.origin_node_name,
                        total_bytes as i64,
                        total_files as i64,
                        now,
                        commit_id,
                    ],
                )?;
                if !input.files.is_empty() {
                    conn.execute(
                        "DELETE FROM pending_commit_files WHERE commit_id = ?1",
                        params![commit_id],
                    )?;
                    for f in &input.files {
                        let rel = normalize_rel_path(&f.rel_path)?;
                        let chunks_json = serde_json::to_string(&f.chunks)?;
                        conn.execute(
                            "INSERT INTO pending_commit_files (
                                commit_id, rel_path, blake3_hash, raw_size, file_role, layout, chunks_json, uploaded
                             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                            params![
                                commit_id,
                                rel,
                                f.blake3_hash.trim().to_ascii_lowercase(),
                                f.raw_size as i64,
                                f.role.as_str(),
                                f.layout.as_str(),
                                chunks_json,
                            ],
                        )?;
                    }
                }
                Ok(())
            })();
            if let Err(err) = tx_res {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(err);
            }
            conn.execute_batch("COMMIT")?;
            return self.get_version(&commit_id);
        }

        let total_bytes: u64 = input.files.iter().map(|f| f.raw_size).sum();
        let total_files = input.files.len() as u64;
        let version = Version {
            id: commit_id.clone(),
            variant_id,
            parent_version_id: input.parent_commit_ids.first().cloned(),
            branch_name: branch_name.clone(),
            version_label: input.version_label,
            message: input.message,
            is_release: input.is_release,
            source_type: input.source_type,
            source_ref: input.source_ref,
            thumbnail_path: input.thumbnail_path,
            total_raw_size: total_bytes,
            total_stored_size: 0,
            file_count: total_files,
            pmx_stats: input.pmx_stats,
            created_at,
            sync_state: CommitSyncState::RemoteStub,
            origin_node_id: input.origin_node_id,
            origin_node_name: input.origin_node_name,
            uploaded_files: 0,
            total_files,
            uploaded_bytes: 0,
            total_bytes,
            sync_updated_at: now,
        };

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            self.insert_version(&version)?;
            if !input.parent_commit_ids.is_empty() {
                self.insert_commit_parents(&commit_id, &input.parent_commit_ids)?;
            }
            for f in &input.files {
                let rel = normalize_rel_path(&f.rel_path)?;
                let chunks_json = serde_json::to_string(&f.chunks)?;
                conn.execute(
                    "INSERT INTO pending_commit_files (
                        commit_id, rel_path, blake3_hash, raw_size, file_role, layout, chunks_json, uploaded
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                    params![
                        commit_id,
                        rel,
                        f.blake3_hash.trim().to_ascii_lowercase(),
                        f.raw_size as i64,
                        f.role.as_str(),
                        f.layout.as_str(),
                        chunks_json,
                    ],
                )?;
            }
            if input.advance_branch_ref {
                let _ = self.advance_branch_ref(
                    &asset_id,
                    &branch_name,
                    &commit_id,
                    "remote_stub_sync",
                )?;
            }
            Ok(())
        })();
        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;
        self.get_version(&commit_id)
    }

    /// Moves a local commit's `version_files` manifest into `pending_commit_files` and marks it `remote_stub`.
    pub fn demote_commit_to_remote_stub(
        &self,
        commit_id: &str,
        origin_node_id: &str,
        origin_node_name: &str,
    ) -> VaultResult<Version> {
        let ver = self.get_version(commit_id)?;
        if ver.sync_state == CommitSyncState::RemoteStub {
            return Ok(ver);
        }
        let vfiles = self.list_version_files(commit_id)?;
        let now = Utc::now().to_rfc3339();
        let total_files = vfiles.len() as u64;
        let total_bytes: u64 = vfiles.iter().map(|f| f.raw_size).sum();

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            conn.execute(
                "DELETE FROM pending_commit_files WHERE commit_id = ?1",
                params![commit_id],
            )?;
            for vf in &vfiles {
                let layout = self
                    .get_file_layout(&vf.blake3_hash)?
                    .map(|l| l.layout_kind)
                    .unwrap_or(LayoutKind::WholeBlob);
                let chunks: Vec<PendingCommitChunkRef> = if layout == LayoutKind::Chunked {
                    self.list_file_chunks(&vf.blake3_hash)?
                        .into_iter()
                        .map(|c| PendingCommitChunkRef {
                            ordinal: c.ordinal,
                            offset: c.offset,
                            chunk_hash: c.chunk_hash,
                            raw_size: c.raw_size,
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let chunks_json = serde_json::to_string(&chunks)?;
                conn.execute(
                    "INSERT INTO pending_commit_files (
                        commit_id, rel_path, blake3_hash, raw_size, file_role, layout, chunks_json, uploaded
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                    params![
                        commit_id,
                        vf.rel_path,
                        vf.blake3_hash,
                        vf.raw_size as i64,
                        vf.role.as_str(),
                        layout.as_str(),
                        chunks_json,
                    ],
                )?;
            }
            conn.execute(
                "DELETE FROM version_files WHERE version_id = ?1",
                params![commit_id],
            )?;
            conn.execute(
                "UPDATE versions
                 SET sync_state = 'remote_stub',
                     origin_node_id = CASE WHEN ?1 != '' THEN ?1 ELSE origin_node_id END,
                     origin_node_name = CASE WHEN ?2 != '' THEN ?2 ELSE origin_node_name END,
                     uploaded_files = 0,
                     total_files = ?3,
                     uploaded_bytes = 0,
                     total_bytes = ?4,
                     sync_updated_at = ?5
                 WHERE id = ?6",
                params![
                    origin_node_id,
                    origin_node_name,
                    total_files as i64,
                    total_bytes as i64,
                    now,
                    commit_id
                ],
            )?;
            Ok(())
        })();
        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        let _ = self.recompute_blob_ref_counts();
        self.get_version(commit_id)
    }

    pub fn list_pending_commit_protected_hashes(
        &self,
    ) -> VaultResult<(Vec<String>, HashSet<String>, HashSet<String>)> {
        let mut commit_stmt = self.connection().prepare(
            "SELECT id FROM versions WHERE sync_state IN ('placeholder', 'uploading')",
        )?;
        let commit_ids: Vec<String> = commit_stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        drop(commit_stmt);

        if commit_ids.is_empty() {
            return Ok((Vec::new(), HashSet::new(), HashSet::new()));
        }

        let mut blob_hashes = HashSet::new();
        let mut chunk_hashes = HashSet::new();
        let mut stmt = self.connection().prepare(
            "SELECT pcf.blake3_hash, pcf.chunks_json
             FROM pending_commit_files pcf
             JOIN versions v ON v.id = pcf.commit_id
             WHERE v.sync_state IN ('placeholder', 'uploading')",
        )?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (bh, chunks_json) in rows {
            if !bh.trim().is_empty() {
                blob_hashes.insert(bh.trim().to_ascii_lowercase());
            }
            if let Ok(chunks) = serde_json::from_str::<Vec<PendingCommitChunkRef>>(&chunks_json) {
                for c in chunks {
                    if !c.chunk_hash.trim().is_empty() {
                        chunk_hashes.insert(c.chunk_hash.trim().to_ascii_lowercase());
                    }
                }
            }
        }
        Ok((commit_ids, blob_hashes, chunk_hashes))
    }

    // -------------------------------------------------------------------------
    // Blob LRU Access Tracking & Eviction Candidates
    // -------------------------------------------------------------------------

    pub fn touch_blob_lru(&self, blake3_hash: &str, pinned: Option<bool>) -> VaultResult<()> {
        let hash = blake3_hash.trim().to_ascii_lowercase();
        if hash.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        match pinned {
            Some(p) => {
                self.connection().execute(
                    "INSERT INTO blob_access_lru (blake3_hash, last_accessed_at, pinned)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(blake3_hash) DO UPDATE SET
                        last_accessed_at = excluded.last_accessed_at,
                        pinned = excluded.pinned",
                    params![hash, now, if p { 1 } else { 0 }],
                )?;
            }
            None => {
                self.connection().execute(
                    "INSERT INTO blob_access_lru (blake3_hash, last_accessed_at, pinned)
                     VALUES (?1, ?2, 0)
                     ON CONFLICT(blake3_hash) DO UPDATE SET
                        last_accessed_at = excluded.last_accessed_at",
                    params![hash, now],
                )?;
            }
        }
        Ok(())
    }

    pub fn set_blob_lru_pinned(&self, blake3_hash: &str, pinned: bool) -> VaultResult<()> {
        let hash = blake3_hash.trim().to_ascii_lowercase();
        if hash.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        self.connection().execute(
            "INSERT INTO blob_access_lru (blake3_hash, last_accessed_at, pinned)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(blake3_hash) DO UPDATE SET pinned = excluded.pinned",
            params![hash, now, if pinned { 1 } else { 0 }],
        )?;
        Ok(())
    }

    pub fn delete_blob_lru(&self, blake3_hash: &str) -> VaultResult<()> {
        let hash = blake3_hash.trim().to_ascii_lowercase();
        if hash.is_empty() {
            return Ok(());
        }
        self.connection().execute(
            "DELETE FROM blob_access_lru WHERE blake3_hash = ?1",
            params![hash],
        )?;
        Ok(())
    }

    /// Lists LRU-ordered blobs eligible for edge-mirror cache eviction.
    /// Never includes pinned blobs, skill blobs, tool bundle blobs, active project blobs,
    /// placeholder/uploading blobs, thumbnails, preview GLB sidecars, local-origin commits,
    /// or pinned asset/branch commits.
    pub fn list_evictable_blobs_lru(
        &self,
        local_node_id: &str,
        pinned_asset_ids: &[String],
        pinned_branches: &[String],
    ) -> VaultResult<Vec<BlobLruEntry>> {
        self.list_evictable_blobs_lru_with_options(
            local_node_id,
            pinned_asset_ids,
            pinned_branches,
            true,
        )
    }

    /// Lists LRU-ordered blobs eligible for edge-mirror cache eviction with optional
    /// protection for blobs belonging to `reference` assets.
    pub fn list_evictable_blobs_lru_with_options(
        &self,
        local_node_id: &str,
        pinned_asset_ids: &[String],
        pinned_branches: &[String],
        protect_references: bool,
    ) -> VaultResult<Vec<BlobLruEntry>> {
        let mut protected: HashSet<String> = self.list_all_skill_protected_blob_hashes()?;
        protected.extend(self.list_tool_bundle_referenced_hashes()?);
        protected.extend(self.list_project_referenced_hashes()?);
        let (_, pending_blobs, _) = self.list_pending_commit_protected_hashes()?;
        protected.extend(pending_blobs);

        // Protect preview GLB sidecars
        for p in self.list_all_blob_preview_glbs()? {
            if !p.glb_blake3_hash.is_empty() {
                protected.insert(p.glb_blake3_hash);
            }
        }

        // Protect non-reference thumbnails referenced inside version_files; reference thumbnails
        // are governed by `protect_references` so blobs shared with a model thumbnail stay protected.
        {
            let mut stmt = self.connection().prepare(
                "SELECT DISTINCT vf.blake3_hash
                 FROM version_files vf
                 JOIN versions v ON v.id = vf.version_id
                 LEFT JOIN assets a ON a.legacy_variant_id = v.variant_id OR a.id = v.variant_id
                 WHERE vf.role = 'thumbnail' AND COALESCE(a.kind, 'model') != 'reference'",
            )?;
            for r in stmt.query_map([], |row| row.get::<_, String>(0))? {
                protected.insert(r?);
            }
        }

        // Protect reference asset blobs when reference caching is enabled
        if protect_references {
            let mut stmt = self.connection().prepare(
                "SELECT DISTINCT vf.blake3_hash
                 FROM version_files vf
                 JOIN versions v ON v.id = vf.version_id
                 JOIN assets a ON a.legacy_variant_id = v.variant_id OR a.id = v.variant_id
                 WHERE a.kind = 'reference'",
            )?;
            for r in stmt.query_map([], |row| row.get::<_, String>(0))? {
                protected.insert(r?);
            }
        }

        // Protect local-origin commits
        if !local_node_id.trim().is_empty() {
            let mut stmt = self.connection().prepare(
                "SELECT DISTINCT vf.blake3_hash
                 FROM version_files vf
                 JOIN versions v ON v.id = vf.version_id
                 WHERE v.origin_node_id = ?1 OR v.origin_node_id = ''",
            )?;
            for r in stmt.query_map(params![local_node_id.trim()], |row| row.get::<_, String>(0))? {
                protected.insert(r?);
            }
        }

        // Protect pinned assets (all commits)
        for aid in pinned_asset_ids {
            let aid_clean = aid.trim();
            if aid_clean.is_empty() {
                continue;
            }
            let mut stmt = self.connection().prepare(
                "SELECT DISTINCT vf.blake3_hash
                 FROM version_files vf
                 JOIN versions v ON v.id = vf.version_id
                 LEFT JOIN assets a ON a.legacy_variant_id = v.variant_id
                 WHERE a.id = ?1 OR v.variant_id = ?1",
            )?;
            for r in stmt.query_map(params![aid_clean], |row| row.get::<_, String>(0))? {
                protected.insert(r?);
            }
        }

        // Protect pinned branches ("assetId:branchName")
        for spec in pinned_branches {
            let Some((aid, branch)) = spec.split_once(':') else {
                continue;
            };
            let aid_clean = aid.trim();
            let branch_clean = branch.trim();
            if aid_clean.is_empty() || branch_clean.is_empty() {
                continue;
            }
            let mut stmt = self.connection().prepare(
                "SELECT DISTINCT vf.blake3_hash
                 FROM version_files vf
                 JOIN versions v ON v.id = vf.version_id
                 LEFT JOIN assets a ON a.legacy_variant_id = v.variant_id
                 WHERE (a.id = ?1 OR v.variant_id = ?1) AND v.branch_name = ?2",
            )?;
            for r in stmt.query_map(params![aid_clean, branch_clean], |row| row.get::<_, String>(0))? {
                protected.insert(r?);
            }
        }

        let mut stmt = self.connection().prepare(
            "SELECT b.blake3_hash,
                    COALESCE(l.last_accessed_at, b.created_at) AS last_access,
                    COALESCE(l.pinned, 0) AS is_pinned,
                    b.raw_size,
                    b.stored_size,
                    COALESCE(fl.layout_kind, 'whole_blob') AS layout_kind
             FROM blobs b
             LEFT JOIN blob_access_lru l ON l.blake3_hash = b.blake3_hash
             LEFT JOIN file_layouts fl ON fl.file_hash = b.blake3_hash
             WHERE COALESCE(l.pinned, 0) = 0
             ORDER BY last_access ASC, b.stored_size DESC",
        )?;
        let rows: Vec<BlobLruEntry> = stmt
            .query_map([], |row| {
                let kind_str: String = row.get(5)?;
                Ok(BlobLruEntry {
                    blake3_hash: row.get(0)?,
                    last_accessed_at: row.get(1)?,
                    pinned: row.get::<_, i64>(2)? != 0,
                    raw_size: row.get::<_, i64>(3)?.max(0) as u64,
                    stored_size: row.get::<_, i64>(4)?.max(0) as u64,
                    layout_kind: LayoutKind::from_db_str(&kind_str),
                })
            })?
            .collect::<Result<_, _>>()?;

        Ok(rows
            .into_iter()
            .filter(|e| !protected.contains(&e.blake3_hash))
            .collect())
    }

    // -------------------------------------------------------------------------
    // Incremental Catalog Delta Export
    // -------------------------------------------------------------------------

    pub fn get_catalog_delta_since(
        &self,
        since: Option<&str>,
        server_node_id: &str,
        server_node_name: &str,
    ) -> VaultResult<CatalogDeltaSummary> {
        self.get_catalog_delta_since_with_options(since, server_node_id, server_node_name, false)
    }

    pub fn get_catalog_delta_since_with_options(
        &self,
        since: Option<&str>,
        server_node_id: &str,
        server_node_name: &str,
        include_all_references: bool,
    ) -> VaultResult<CatalogDeltaSummary> {
        let since_clean = since.map(str::trim).filter(|s| !s.is_empty());
        let all_characters = self.list_all_characters_raw()?;
        let skins = self.list_all_skins_raw()?;
        let all_variants = self.list_variants()?;
        let all_assets = self.list_assets()?;

        let mut reference_metas: Vec<ReferenceMetaRecord> =
            self.list_all_reference_meta()?.into_values().collect();
        reference_metas.sort_by(|a, b| a.asset_id.cmp(&b.asset_id));

        let ref_asset_ids: HashSet<String> = all_assets
            .iter()
            .filter(|a| a.kind == "reference")
            .map(|a| a.id.clone())
            .collect();
        let ref_variant_ids: HashSet<String> = all_assets
            .iter()
            .filter(|a| a.kind == "reference")
            .flat_map(|a| std::iter::once(a.id.clone()).chain(a.legacy_variant_id.clone()))
            .collect();

        let mut versions: Vec<Version> = self
            .list_all_versions_raw()?
            .into_iter()
            .filter(|v| {
                let is_ref_version =
                    include_all_references && ref_variant_ids.contains(&v.variant_id);
                is_ref_version
                    || since_clean
                        .map(|s| v.created_at.as_str() >= s || v.sync_updated_at.as_str() >= s)
                        .unwrap_or(true)
            })
            .collect();
        versions.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });

        let refs: Vec<RefRecord> = self
            .list_all_refs_raw()?
            .into_iter()
            .filter(|r| {
                let is_ref_ref = include_all_references && ref_asset_ids.contains(&r.asset_id);
                is_ref_ref
                    || since_clean
                        .map(|s| r.updated_at.as_str() >= s)
                        .unwrap_or(true)
            })
            .collect();

        // Always include ancestor assets, variants, skins, and characters referenced by
        // delta.versions, delta.refs, or reference metadata even when their updated_at < since.
        let mut needed_variant_ids: HashSet<String> =
            versions.iter().map(|v| v.variant_id.clone()).collect();
        let mut needed_asset_ids: HashSet<String> =
            refs.iter().map(|r| r.asset_id.clone()).collect();
        if let Some(s) = since_clean {
            for rm in &reference_metas {
                if include_all_references || rm.updated_at.as_str() >= s {
                    needed_asset_ids.insert(rm.asset_id.clone());
                }
            }
        }
        if include_all_references {
            needed_asset_ids.extend(ref_asset_ids.iter().cloned());
        }

        let assets: Vec<AssetRecord> = all_assets
            .into_iter()
            .filter(|a| {
                let updated = since_clean
                    .map(|s| a.updated_at.as_str() >= s)
                    .unwrap_or(true);
                let ref_by_asset = needed_asset_ids.contains(&a.id);
                let ref_by_variant = a
                    .legacy_variant_id
                    .as_ref()
                    .map(|vid| needed_variant_ids.contains(vid))
                    .unwrap_or(false);
                if updated || ref_by_asset || ref_by_variant {
                    if let Some(ref vid) = a.legacy_variant_id {
                        needed_variant_ids.insert(vid.clone());
                    }
                    needed_asset_ids.insert(a.id.clone());
                    true
                } else {
                    false
                }
            })
            .collect();

        let mut needed_skin_ids: HashSet<String> = HashSet::new();
        let variants: Vec<Variant> = all_variants
            .into_iter()
            .filter(|v| {
                let updated = since_clean
                    .map(|s| v.updated_at.as_str() >= s)
                    .unwrap_or(true);
                if updated || needed_variant_ids.contains(&v.id) {
                    needed_skin_ids.insert(v.skin_id.clone());
                    true
                } else {
                    false
                }
            })
            .collect();

        let mut needed_character_ids: HashSet<String> = HashSet::new();
        for sk in &skins {
            if needed_skin_ids.contains(&sk.id) {
                needed_character_ids.insert(sk.character_id.clone());
            }
        }

        let characters: Vec<Character> = all_characters
            .into_iter()
            .filter(|c| {
                let updated = since_clean
                    .map(|s| c.updated_at.as_str() >= s)
                    .unwrap_or(true);
                updated || needed_character_ids.contains(&c.id)
            })
            .collect();

        // Populate pending/manifest entries for every returned version so edge mirrors can create stubs
        let mut pending_files_by_commit: HashMap<String, Vec<PendingCommitFileRecord>> =
            HashMap::new();
        for v in &versions {
            let pending = self.list_pending_commit_files(&v.id)?;
            if !pending.is_empty() {
                pending_files_by_commit.insert(v.id.clone(), pending);
            } else {
                let vfiles = self.list_version_files(&v.id)?;
                if !vfiles.is_empty() {
                    let mut out = Vec::with_capacity(vfiles.len());
                    for vf in vfiles {
                        let layout = self
                            .get_file_layout(&vf.blake3_hash)?
                            .map(|l| l.layout_kind)
                            .unwrap_or(LayoutKind::WholeBlob);
                        let chunks = if layout == LayoutKind::Chunked {
                            self.list_file_chunks(&vf.blake3_hash)?
                                .into_iter()
                                .map(|c| PendingCommitChunkRef {
                                    ordinal: c.ordinal,
                                    offset: c.offset,
                                    chunk_hash: c.chunk_hash,
                                    raw_size: c.raw_size,
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        out.push(PendingCommitFileRecord {
                            commit_id: v.id.clone(),
                            rel_path: vf.rel_path,
                            blake3_hash: vf.blake3_hash,
                            raw_size: vf.raw_size,
                            file_role: vf.role,
                            layout,
                            chunks,
                            uploaded: v.sync_state == CommitSyncState::Complete,
                        });
                    }
                    pending_files_by_commit.insert(v.id.clone(), out);
                }
            }
        }

        let branch_compositions = self.list_all_branch_compositions_raw()?;
        let part_slots = self.get_part_slot_registry().unwrap_or_default();
        let preview_glbs = self.list_all_blob_preview_glbs()?;
        let skill_manifest = self.get_skills_manifest(None)?.skills;
        let deleted_variant_ids = self.list_deletion_tombstones("variant", since_clean)?;
        let deleted_commit_ids = self.list_deletion_tombstones("commit", since_clean)?;

        Ok(CatalogDeltaSummary {
            server_node_id: server_node_id.to_string(),
            server_node_name: server_node_name.to_string(),
            generated_at: Utc::now().to_rfc3339(),
            since: since_clean.map(ToOwned::to_owned),
            characters,
            skins,
            variants,
            assets,
            versions,
            refs,
            pending_files_by_commit,
            branch_compositions,
            part_slots,
            preview_glbs,
            reference_metas,
            skill_manifest,
            deleted_variant_ids,
            deleted_commit_ids,
        })
    }

    // -------------------------------------------------------------------------
    // Internal helpers
    // -------------------------------------------------------------------------

    fn recompute_placeholder_cas_presence(
        &self,
        cas: &CasStore,
        commit_id: &str,
    ) -> VaultResult<(Vec<String>, Vec<String>, u64, u64)> {
        let rows = self.list_pending_commit_files(commit_id)?;
        let mut missing_blobs = Vec::new();
        let mut missing_chunks = Vec::new();
        let mut seen_b = HashSet::new();
        let mut seen_c = HashSet::new();
        let mut uploaded_files = 0u64;
        let mut uploaded_bytes = 0u64;

        for pf in rows {
            let present = match pf.layout {
                LayoutKind::WholeBlob => {
                    let ok = cas.locate_existing_blob(&pf.blake3_hash)?.is_some();
                    if !ok && seen_b.insert(pf.blake3_hash.clone()) {
                        missing_blobs.push(pf.blake3_hash.clone());
                    }
                    ok
                }
                LayoutKind::Chunked => {
                    let mut all_ok = !pf.chunks.is_empty();
                    for c in &pf.chunks {
                        if cas.locate_existing_chunk(&c.chunk_hash)?.is_none() {
                            all_ok = false;
                            if seen_c.insert(c.chunk_hash.clone()) {
                                missing_chunks.push(c.chunk_hash.clone());
                            }
                        }
                    }
                    all_ok
                }
            };
            if present {
                uploaded_files += 1;
                uploaded_bytes += pf.raw_size;
                if !pf.uploaded {
                    let _ = self.connection().execute(
                        "UPDATE pending_commit_files SET uploaded = 1 WHERE commit_id = ?1 AND rel_path = ?2",
                        params![commit_id, pf.rel_path],
                    );
                }
            }
        }
        Ok((missing_blobs, missing_chunks, uploaded_files, uploaded_bytes))
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_asset_for_sync_stub(
        &self,
        preferred_asset_id: Option<&str>,
        preferred_variant_id: Option<&str>,
        character_name: &str,
        skin_name: &str,
        variant_name: &str,
        work_dir: &str,
        asset_kind: Option<&str>,
        tags: &[String],
    ) -> VaultResult<(String, String)> {
        if let Some(aid) = preferred_asset_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(asset) = self.get_asset_record(aid) {
                if let Some(vid) = asset.legacy_variant_id {
                    return Ok((asset.id, vid));
                }
            }
        }
        let ch = self.upsert_character(
            if character_name.trim().is_empty() {
                "未分类"
            } else {
                character_name.trim()
            },
            None,
            None,
            None,
        )?;
        let sk = self.upsert_skin(&ch.id, skin_name.trim(), None, None)?;
        let var = self.upsert_variant_with_id(
            preferred_variant_id.or(preferred_asset_id),
            &sk.id,
            variant_name.trim(),
            work_dir,
            None,
            Some(tags),
            None,
            None,
            None,
        )?;
        let aid = self.ensure_asset_for_variant_stub(&var.id, &var.name, "sync")?;
        if let Some(kind) = asset_kind.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = self.set_asset_kind(&aid, kind);
        }
        Ok((aid, var.id))
    }

    fn get_asset_id_by_variant(&self, variant_id: &str) -> VaultResult<Option<String>> {
        self.connection()
            .query_row(
                "SELECT id FROM assets WHERE legacy_variant_id = ?1 LIMIT 1",
                params![variant_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    fn ensure_asset_for_variant_stub(
        &self,
        variant_id: &str,
        name: &str,
        origin: &str,
    ) -> VaultResult<String> {
        if let Some(existing) = self.get_asset_id_by_variant(variant_id)? {
            return Ok(existing);
        }
        let now = Utc::now().to_rfc3339();
        self.connection().execute(
            "INSERT OR IGNORE INTO assets (id, kind, name, legacy_variant_id, origin, status, workspace_id, created_at, updated_at)
             VALUES (?1, 'model', ?2, ?1, ?3, 'active', NULL, ?4, ?4)",
            params![variant_id, name, origin, now],
        )?;
        Ok(variant_id.to_string())
    }

    fn list_all_characters_raw(&self) -> VaultResult<Vec<Character>> {
        let mut stmt = self.connection().prepare(
            "SELECT id, name, sort_order, notes, cover_path, created_at, updated_at
             FROM characters ORDER BY sort_order ASC, name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Character {
                id: row.get(0)?,
                name: row.get(1)?,
                sort_order: row.get(2)?,
                notes: row.get(3)?,
                cover_path: row.get(4)?,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    fn list_all_skins_raw(&self) -> VaultResult<Vec<Skin>> {
        let mut stmt = self.connection().prepare(
            "SELECT id, character_id, name, description, sort_order FROM skins ORDER BY sort_order ASC, name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Skin {
                id: row.get(0)?,
                character_id: row.get(1)?,
                name: row.get(2)?,
                description: row.get(3)?,
                sort_order: row.get(4)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    fn list_all_branch_compositions_raw(&self) -> VaultResult<Vec<BranchCompositionRecord>> {
        let mut stmt = self.connection().prepare(
            "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name,
                    compose_mode, branch_role, auto_sync, preserve_local_overlays,
                    last_synced_base_commit_id, last_synced_branch_commit_id,
                    last_sync_status, last_sync_message, last_sync_report_json,
                    recipe_json, created_at, updated_at
             FROM branch_compositions ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let compose_mode: String = row.get(5)?;
            let branch_role: String = row.get(6)?;
            let report_json: Option<String> = row.get(13)?;
            let recipe_json: Option<String> = row.get(14)?;
            Ok(BranchCompositionRecord {
                id: row.get(0)?,
                asset_id: row.get(1)?,
                branch_name: row.get(2)?,
                base_asset_id: row.get(3)?,
                base_branch_name: row.get(4)?,
                compose_mode: crate::models::BranchComposeMode::from_db_str(&compose_mode),
                branch_role: crate::models::BranchRole::from_db_str(&branch_role),
                auto_sync: row.get::<_, i64>(7)? != 0,
                preserve_local_overlays: row.get::<_, i64>(8)? != 0,
                last_synced_base_commit_id: row.get(9)?,
                last_synced_branch_commit_id: row.get(10)?,
                last_sync_status: row.get(11)?,
                last_sync_message: row.get(12)?,
                last_sync_report: report_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok()),
                recipe: recipe_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok()),
                created_at: row.get(15)?,
                updated_at: row.get(16)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }
}

fn map_pending_commit_file(row: &rusqlite::Row<'_>) -> rusqlite::Result<PendingCommitFileRecord> {
    let role_str: String = row.get(4)?;
    let layout_str: String = row.get(5)?;
    let chunks_str: String = row.get(6)?;
    let chunks: Vec<PendingCommitChunkRef> =
        serde_json::from_str(&chunks_str).unwrap_or_default();
    Ok(PendingCommitFileRecord {
        commit_id: row.get(0)?,
        rel_path: row.get(1)?,
        blake3_hash: row.get(2)?,
        raw_size: row.get::<_, i64>(3)?.max(0) as u64,
        file_role: FileRole::from_db_str(&role_str),
        layout: LayoutKind::from_db_str(&layout_str),
        chunks,
        uploaded: row.get::<_, i64>(7)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AppSettings;
    use crate::VaultEngine;
    use tempfile::tempdir;

    #[test]
    fn mirror_settings_keys_are_protected_and_round_trip() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        assert!(VaultDb::is_protected_internal_setting_key(EDGE_MIRROR_CONFIG_KEY));
        assert!(VaultDb::is_protected_internal_setting_key(EDGE_MIRROR_STATE_KEY));
        assert!(VaultDb::is_protected_internal_setting_key(
            VaultDb::EDGE_MIRROR_CONFIG_SETTING_KEY
        ));
        assert!(VaultDb::is_protected_internal_setting_key(
            VaultDb::EDGE_MIRROR_STATE_SETTING_KEY
        ));

        let cfg = EdgeMirrorConfig {
            node_id: "node-edge-1".into(),
            node_name: "Home PC".into(),
            mode: EdgeMirrorMode::EdgeMirror,
            enabled: true,
            remote_url: "http://192.168.31.77:17420/".into(),
            remote_token: "secret-tok".into(),
            sync_interval_mins: 15,
            max_cache_bytes: 10_000_000_000,
            auto_hydrate_on_demand: true,
            sync_skills: true,
            sync_thumbnails: true,
            sync_glb_previews: true,
            sync_references: true,
            pinned_asset_ids: vec!["asset-1".into()],
            pinned_branches: vec!["asset-1:main".into()],
        };
        assert!(EdgeMirrorConfig::default().sync_references);
        let legacy: EdgeMirrorConfig = serde_json::from_str(
            r#"{
                "nodeId": "legacy-edge",
                "nodeName": "Legacy PC",
                "mode": "edge_mirror",
                "enabled": true,
                "remoteUrl": "http://192.168.31.77:17420",
                "syncSkills": true,
                "syncThumbnails": true,
                "syncGlbPreviews": true
            }"#,
        )
        .unwrap();
        assert!(legacy.sync_references);
        let saved = engine.save_edge_mirror_config(&cfg).unwrap();
        assert_eq!(saved.remote_url, "http://192.168.31.77:17420");
        assert!(saved.sync_references);

        let app_settings = engine.db().load_app_settings(&AppSettings::default()).unwrap();
        assert!(!app_settings.extra.contains_key(EDGE_MIRROR_CONFIG_KEY));

        let mut modified = app_settings;
        modified
            .extra
            .insert(EDGE_MIRROR_CONFIG_KEY.into(), "evil-overwrite".into());
        engine.db().save_app_settings(&modified).unwrap();
        let reloaded = engine.get_edge_mirror_config().unwrap();
        assert_eq!(reloaded.remote_token, "secret-tok");
        assert_eq!(reloaded.node_name, "Home PC");
        assert!(reloaded.sync_references);

        let state = EdgeMirrorState {
            last_sync_at: Some("2026-12-29T00:00:00Z".into()),
            last_sync_ok: Some(true),
            recent_log: vec![MirrorLogEntry {
                timestamp: "2026-12-29T00:00:00Z".into(),
                level: "info".into(),
                message: "ok".into(),
            }],
            ..EdgeMirrorState::default()
        };
        engine.save_edge_mirror_state(&state).unwrap();
        let st2 = engine.get_edge_mirror_state().unwrap();
        assert_eq!(st2.last_sync_ok, Some(true));
        assert_eq!(st2.recent_log.len(), 1);
    }

    #[test]
    fn placeholder_lifecycle_gc_protection_and_cancel() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let existing_bytes = b"already stored mesh bytes".to_vec();
        let stored = engine.cas().put_bytes(&existing_bytes, Some("mesh.bin")).unwrap();
        engine
            .db()
            .ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )
            .unwrap();
        let missing_bytes = b"not uploaded yet".to_vec();
        let missing_hash = CasStore::hash_bytes(&missing_bytes);

        let ph = engine
            .create_placeholder_commit(CreatePlaceholderCommitInput {
                commit_id: "commit-ph-1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Alice".into(),
                skin_name: Some("Default".into()),
                variant_name: Some("Main".into()),
                variant_work_dir: Some("D:/Alice".into()),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                expected_head_id: None,
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "uploading".into(),
                is_release: false,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "node-pc".into(),
                origin_node_name: "PC".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![
                    PlaceholderFileInput {
                        rel_path: "mesh.bin".into(),
                        blake3_hash: stored.blake3_hash.clone(),
                        raw_size: stored.raw_size,
                        role: FileRole::Other,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                    PlaceholderFileInput {
                        rel_path: "tex.png".into(),
                        blake3_hash: missing_hash.clone(),
                        raw_size: missing_bytes.len() as u64,
                        role: FileRole::Texture,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                ],
            })
            .unwrap();
        assert!(!ph.existed);
        assert_eq!(ph.uploaded_files, 1);
        assert_eq!(ph.total_files, 2);
        assert_eq!(ph.sync_state, CommitSyncState::Uploading);
        assert_eq!(ph.missing_blobs, vec![missing_hash.clone()]);
        assert_eq!(engine.list_placeholder_commits().unwrap().len(), 1);

        // Graph availability reflects uploading state
        let graph = engine.get_asset_graph(&ph.asset_id).unwrap();
        assert_eq!(graph.commits[0].availability, "uploading");

        // GC protects placeholder commit & its already-uploaded blob
        let gc = engine.gc_v2_with_pins(false, &HashSet::new()).unwrap();
        assert!(
            gc.retained_reasons
                .iter()
                .any(|r| r.contains("待同步占位提交保护")),
            "expected placeholder GC protection reason, got {:?}",
            gc.retained_reasons
        );
        let sweep = engine.sweep_unreferenced_storage().unwrap();
        assert_eq!(sweep.removed_blobs, 0);
        assert!(engine.cas().locate_existing_blob(&stored.blake3_hash).unwrap().is_some());

        // Progress update marks uploaded path
        let prog = engine
            .update_placeholder_progress(
                "commit-ph-1",
                PlaceholderProgressUpdate {
                    uploaded_files: None,
                    uploaded_bytes: None,
                    uploaded_paths: vec!["tex.png".into()],
                    status_note: None,
                },
            )
            .unwrap();
        assert_eq!(prog.uploaded_files, 2);
        assert_eq!(prog.sync_state, CommitSyncState::Uploading);

        // Upload missing blob and promote
        let stored2 = engine.cas().put_bytes(&missing_bytes, Some("tex.png")).unwrap();
        engine
            .db()
            .ensure_blob_present(
                &stored2.blake3_hash,
                stored2.raw_size,
                stored2.stored_size,
                stored2.compression,
            )
            .unwrap();
        let promoted = engine.promote_placeholder_commit("commit-ph-1").unwrap();
        assert_eq!(promoted.sync_state, CommitSyncState::Complete);
        assert_eq!(promoted.file_count, 2);
        assert!(engine.list_pending_commit_files("commit-ph-1").unwrap().is_empty());

        // Refuses cancelling a completed commit
        assert!(engine.cancel_placeholder_commit("commit-ph-1").is_err());

        // Second placeholder on top restores branch head when cancelled
        let ph2 = engine
            .create_placeholder_commit(CreatePlaceholderCommitInput {
                commit_id: "commit-ph-2".into(),
                asset_id: Some(ph.asset_id.clone()),
                variant_id: None,
                character_name: "Alice".into(),
                skin_name: Some("Default".into()),
                variant_name: Some("Main".into()),
                variant_work_dir: Some("D:/Alice".into()),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                expected_head_id: Some("commit-ph-1".into()),
                parent_commit_ids: vec!["commit-ph-1".into()],
                version_label: "v2".into(),
                message: "temp".into(),
                is_release: false,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "node-pc".into(),
                origin_node_name: "PC".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![],
            })
            .unwrap();
        assert_eq!(ph2.sync_state, CommitSyncState::Placeholder);
        let cancelled = engine.cancel_placeholder_commit("commit-ph-2").unwrap();
        assert!(cancelled.deleted);
        assert_eq!(cancelled.restored_head_id.as_deref(), Some("commit-ph-1"));
    }

    #[test]
    fn remote_stub_demote_lru_eviction_and_catalog_delta() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let data_remote = b"remote model data payload".to_vec();
        let remote_hash = CasStore::hash_bytes(&data_remote);

        let stub = engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "remote-c1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Bob".into(),
                skin_name: "Default".into(),
                variant_name: "Main".into(),
                variant_work_dir: "D:/Bob".into(),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "from nas".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![PlaceholderFileInput {
                    rel_path: "model.pmx".into(),
                    blake3_hash: remote_hash.clone(),
                    raw_size: data_remote.len() as u64,
                    role: FileRole::Pmx,
                    layout: LayoutKind::WholeBlob,
                    chunks: vec![],
                }],
            })
            .unwrap();
        assert_eq!(stub.sync_state, CommitSyncState::RemoteStub);
        assert!(engine.db().find_pending_commit_for_blob(&remote_hash).unwrap().is_some());

        // Hydrate blob & promote
        let stored = engine.cas().put_bytes(&data_remote, Some("model.pmx")).unwrap();
        engine
            .db()
            .ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )
            .unwrap();
        let promoted = engine.promote_remote_stub_commit("remote-c1").unwrap();
        assert_eq!(promoted.sync_state, CommitSyncState::Complete);

        // Touch LRU: unpinned -> evictable; pinned -> not evictable
        engine.touch_blob_lru(&remote_hash, Some(false)).unwrap();
        let evictable = engine
            .list_evictable_blobs_lru("edge-local", &[], &[])
            .unwrap();
        assert_eq!(evictable.len(), 1);
        assert_eq!(evictable[0].blake3_hash, remote_hash);

        let asset_id = engine
            .db()
            .resolve_asset_ids(&promoted.variant_id)
            .unwrap()
            .0;
        assert!(engine
            .list_evictable_blobs_lru("edge-local", &[asset_id], &[])
            .unwrap()
            .is_empty());
        assert!(engine
            .list_evictable_blobs_lru("nas-1", &[], &[])
            .unwrap()
            .is_empty());

        engine.touch_blob_lru(&remote_hash, Some(true)).unwrap();
        assert!(engine
            .list_evictable_blobs_lru("edge-local", &[], &[])
            .unwrap()
            .is_empty());

        // Demote back to remote_stub preserves manifest in pending_commit_files
        let demoted = engine
            .demote_commit_to_remote_stub("remote-c1", "nas-1", "NAS")
            .unwrap();
        assert_eq!(demoted.sync_state, CommitSyncState::RemoteStub);
        assert_eq!(engine.list_pending_commit_files("remote-c1").unwrap().len(), 1);
        assert!(engine.db().list_version_files("remote-c1").unwrap().is_empty());

        // Catalog delta returns version + pending manifest
        let delta = engine
            .get_catalog_delta_since(None, "nas-1", "NAS")
            .unwrap();
        assert_eq!(delta.versions.len(), 1);
        assert!(delta.pending_files_by_commit.contains_key("remote-c1"));
    }

    #[test]
    fn edge_mirror_prefs_is_protected_from_app_settings() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        assert!(VaultDb::is_protected_internal_setting_key(EDGE_MIRROR_PREFS_KEY));
        assert!(VaultDb::is_protected_internal_setting_key(
            VaultDb::EDGE_MIRROR_PREFS_SETTING_KEY
        ));

        engine
            .db()
            .set_setting(EDGE_MIRROR_PREFS_KEY, r#"{"pinnedCharacters":["Alice"]}"#)
            .unwrap();
        let mut app_settings = engine.db().load_app_settings(&AppSettings::default()).unwrap();
        assert!(!app_settings.extra.contains_key(EDGE_MIRROR_PREFS_KEY));

        app_settings
            .extra
            .insert(EDGE_MIRROR_PREFS_KEY.into(), r#"{"clobbered":true}"#.into());
        engine.db().save_app_settings(&app_settings).unwrap();
        assert_eq!(
            engine.db().get_setting(EDGE_MIRROR_PREFS_KEY).unwrap().as_deref(),
            Some(r#"{"pinnedCharacters":["Alice"]}"#)
        );
    }

    #[test]
    fn catalog_delta_since_includes_ancestors_and_sorts_versions_chronologically() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        // Create base commit with old timestamps on character/variant/asset
        let c1 = engine
            .create_placeholder_commit(CreatePlaceholderCommitInput {
                commit_id: "delta-c1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Lumine".into(),
                skin_name: Some("Traveler".into()),
                variant_name: Some("Main".into()),
                variant_work_dir: Some("D:/Lumine".into()),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                expected_head_id: None,
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "first".into(),
                is_release: false,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: Some("2026-01-01T00:00:00Z".into()),
                files: vec![],
            })
            .unwrap();
        // Force ancestor rows and c1 to look old (prior to `since`)
        let conn = engine.db().connection();
        conn.execute("UPDATE characters SET updated_at = '2026-01-01T00:00:00Z'", [])
            .unwrap();
        conn.execute("UPDATE variants SET updated_at = '2026-01-01T00:00:00Z'", [])
            .unwrap();
        conn.execute("UPDATE assets SET updated_at = '2026-01-01T00:00:00Z'", [])
            .unwrap();
        conn.execute(
            "UPDATE versions SET created_at = '2026-01-01T00:00:00Z', sync_updated_at = '2026-01-01T00:00:00Z' WHERE id = 'delta-c1'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE refs SET updated_at = '2026-01-01T00:00:00Z'",
            [],
        )
        .unwrap();

        // Add two newer commits inserted out of chronological order
        for (id, ts, label) in [
            ("delta-c3", "2026-06-03T00:00:00Z", "v3"),
            ("delta-c2", "2026-06-02T00:00:00Z", "v2"),
        ] {
            engine
                .create_placeholder_commit(CreatePlaceholderCommitInput {
                    commit_id: id.into(),
                    asset_id: Some(c1.asset_id.clone()),
                    variant_id: None,
                    character_name: "Lumine".into(),
                    skin_name: Some("Traveler".into()),
                    variant_name: Some("Main".into()),
                    variant_work_dir: Some("D:/Lumine".into()),
                    asset_kind: Some("model".into()),
                    variant_tags: vec![],
                    branch_name: "main".into(),
                    expected_head_id: None,
                    parent_commit_ids: vec!["delta-c1".into()],
                    version_label: label.into(),
                    message: label.into(),
                    is_release: false,
                    thumbnail_path: None,
                    pmx_stats: None,
                    origin_node_id: "nas-1".into(),
                    origin_node_name: "NAS".into(),
                    advance_branch_ref: false,
                    created_at: Some(ts.into()),
                    files: vec![],
                })
                .unwrap();
        }
        // Re-age ancestors again to simulate a commit inserted without bumping character/asset updated_at
        conn.execute("UPDATE characters SET updated_at = '2026-01-01T00:00:00Z'", [])
            .unwrap();
        conn.execute("UPDATE variants SET updated_at = '2026-01-01T00:00:00Z'", [])
            .unwrap();
        conn.execute("UPDATE assets SET updated_at = '2026-01-01T00:00:00Z'", [])
            .unwrap();

        let delta = engine
            .get_catalog_delta_since(Some("2026-05-01T00:00:00Z"), "nas-1", "NAS")
            .unwrap();
        let ver_ids: Vec<&str> = delta.versions.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ver_ids, vec!["delta-c2", "delta-c3"]);
        assert!(delta.variants.iter().any(|v| v.id == c1.variant_id));
        assert!(delta.assets.iter().any(|a| a.id == c1.asset_id));
        assert!(delta.characters.iter().any(|c| c.name == "Lumine"));
    }

    #[test]
    fn promote_chunked_pending_commit_uses_zero_stored_size_and_updates_variant_time() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let chunk_data = b"chunk payload bytes for promotion test".to_vec();
        let chunk_info = engine
            .cas()
            .put_chunk(&chunk_data, true)
            .unwrap();
        engine
            .db()
            .ensure_chunk_present(
                &chunk_info.chunk_hash,
                chunk_info.raw_size,
                chunk_info.stored_size,
                chunk_info.codec,
            )
            .unwrap();
        let file_hash = CasStore::hash_bytes(&chunk_data);

        let ph = engine
            .create_placeholder_commit(CreatePlaceholderCommitInput {
                commit_id: "chunk-ph-1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Ganyu".into(),
                skin_name: Some("Default".into()),
                variant_name: Some("Main".into()),
                variant_work_dir: Some("D:/Ganyu".into()),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                expected_head_id: None,
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "chunked".into(),
                is_release: false,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![PlaceholderFileInput {
                    rel_path: "body.blend".into(),
                    blake3_hash: file_hash.clone(),
                    raw_size: chunk_info.raw_size,
                    role: FileRole::Blend,
                    layout: LayoutKind::Chunked,
                    chunks: vec![PendingCommitChunkRef {
                        ordinal: 0,
                        offset: 0,
                        chunk_hash: chunk_info.chunk_hash.clone(),
                        raw_size: chunk_info.raw_size,
                    }],
                }],
            })
            .unwrap();
        // Set an older updated_at and existing active_version_id to verify unconditional bump
        engine
            .db()
            .connection()
            .execute(
                "UPDATE variants SET active_version_id = 'existing', updated_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                params![ph.variant_id],
            )
            .unwrap();

        let promoted = engine.promote_placeholder_commit("chunk-ph-1").unwrap();
        assert_eq!(promoted.sync_state, CommitSyncState::Complete);

        let (stored_size, comp): (i64, String) = engine
            .db()
            .connection()
            .query_row(
                "SELECT stored_size, compression FROM blobs WHERE blake3_hash = ?1",
                params![file_hash],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(stored_size, 0);
        assert_eq!(comp, "chunked");

        let updated_at: String = engine
            .db()
            .connection()
            .query_row(
                "SELECT updated_at FROM variants WHERE id = ?1",
                params![ph.variant_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(updated_at, "2026-01-01T00:00:00Z");
    }

    #[test]
    fn get_commit_manifest_falls_back_to_pending_files_for_stub_and_placeholder() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let present_bytes = b"present texture bytes".to_vec();
        let present = engine.cas().put_bytes(&present_bytes, Some("a.png")).unwrap();
        engine
            .db()
            .ensure_blob_present(
                &present.blake3_hash,
                present.raw_size,
                present.stored_size,
                present.compression,
            )
            .unwrap();
        let missing_hash = CasStore::hash_bytes(b"missing pmx bytes");

        engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "stub-manifest-1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Keqing".into(),
                skin_name: "Default".into(),
                variant_name: "Main".into(),
                variant_work_dir: "D:/Keqing".into(),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "remote stub".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![
                    PlaceholderFileInput {
                        rel_path: "a.png".into(),
                        blake3_hash: present.blake3_hash.clone(),
                        raw_size: present.raw_size,
                        role: FileRole::Texture,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                    PlaceholderFileInput {
                        rel_path: "b.pmx".into(),
                        blake3_hash: missing_hash.clone(),
                        raw_size: 17,
                        role: FileRole::Pmx,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                ],
            })
            .unwrap();

        let manifest = engine.get_commit_manifest("stub-manifest-1").unwrap();
        assert_eq!(manifest.file_count, 2);
        assert_eq!(manifest.files.len(), 2);
        assert!(!manifest.all_available_in_vault);
        assert_eq!(manifest.total_raw_size, present.raw_size + 17);
        let a_entry = manifest.files.iter().find(|f| f.rel_path == "a.png").unwrap();
        let b_entry = manifest.files.iter().find(|f| f.rel_path == "b.pmx").unwrap();
        assert!(a_entry.available_in_vault);
        assert!(!b_entry.available_in_vault);
        assert!(b_entry.is_primary);
    }

    #[test]
    fn delete_blob_record_if_unreferenced_protects_refs_and_cleans_lru() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let bytes = b"lru eviction test payload".to_vec();
        let stored = engine.cas().put_bytes(&bytes, Some("x.bin")).unwrap();
        engine
            .db()
            .ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )
            .unwrap();
        engine.touch_blob_lru(&stored.blake3_hash, Some(false)).unwrap();

        // Still referenced by an active placeholder -> must refuse deletion
        engine
            .create_placeholder_commit(CreatePlaceholderCommitInput {
                commit_id: "lru-ph-1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Albedo".into(),
                skin_name: Some("Default".into()),
                variant_name: Some("Main".into()),
                variant_work_dir: Some("D:/Albedo".into()),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                expected_head_id: None,
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "hold blob".into(),
                is_release: false,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![PlaceholderFileInput {
                    rel_path: "x.bin".into(),
                    blake3_hash: stored.blake3_hash.clone(),
                    raw_size: stored.raw_size,
                    role: FileRole::Other,
                    layout: LayoutKind::WholeBlob,
                    chunks: vec![],
                }],
            })
            .unwrap();
        assert!(!engine
            .delete_blob_record_if_unreferenced(&stored.blake3_hash)
            .unwrap());

        // Cancel placeholder -> blob now unreferenced -> deleted + LRU row removed
        engine.cancel_placeholder_commit("lru-ph-1").unwrap();
        assert!(engine
            .delete_blob_record_if_unreferenced(&stored.blake3_hash)
            .unwrap());
        let lru_cnt: i64 = engine
            .db()
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM blob_access_lru WHERE blake3_hash = ?1",
                params![stored.blake3_hash],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(lru_cnt, 0);

        // Standalone delete_blob_lru helper works directly
        engine.touch_blob_lru(&stored.blake3_hash, Some(false)).unwrap();
        engine.delete_blob_lru(&stored.blake3_hash).unwrap();
        let lru_cnt2: i64 = engine
            .db()
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM blob_access_lru WHERE blake3_hash = ?1",
                params![stored.blake3_hash],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(lru_cnt2, 0);
    }

    #[test]
    fn catalog_delta_include_all_references_pulls_old_reference_sets_and_metas() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let ref_img = b"reference front view png bytes".to_vec();
        let ref_hash = CasStore::hash_bytes(&ref_img);
        let ref_v1 = engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "ref-old-c1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Furina".into(),
                skin_name: "Default".into(),
                variant_name: "Turnaround".into(),
                variant_work_dir: "D:/Refs/Furina".into(),
                asset_kind: Some("reference".into()),
                variant_tags: vec!["ref".into()],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "r1".into(),
                message: "old reference set".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: Some("2026-01-01T00:00:00Z".into()),
                files: vec![PlaceholderFileInput {
                    rel_path: "front.png".into(),
                    blake3_hash: ref_hash.clone(),
                    raw_size: ref_img.len() as u64,
                    role: FileRole::Texture,
                    layout: LayoutKind::WholeBlob,
                    chunks: vec![],
                }],
            })
            .unwrap();
        let ref_asset_id = engine
            .db()
            .resolve_asset_ids(&ref_v1.variant_id)
            .unwrap()
            .0;
        engine
            .db()
            .upsert_reference_meta(&ref_asset_id, "turnaround", "Furina", "Default", "front sheet")
            .unwrap();

        let ref_v2 = engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "ref-old-c2".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Nahida".into(),
                skin_name: "Default".into(),
                variant_name: "Concept".into(),
                variant_work_dir: "D:/Refs/Nahida".into(),
                asset_kind: Some("reference".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "r1".into(),
                message: "second old reference set".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: Some("2026-01-02T00:00:00Z".into()),
                files: vec![PlaceholderFileInput {
                    rel_path: "sheet.png".into(),
                    blake3_hash: CasStore::hash_bytes(b"nahida ref"),
                    raw_size: 10,
                    role: FileRole::Texture,
                    layout: LayoutKind::WholeBlob,
                    chunks: vec![],
                }],
            })
            .unwrap();
        let ref_asset_id_2 = engine
            .db()
            .resolve_asset_ids(&ref_v2.variant_id)
            .unwrap()
            .0;
        engine
            .db()
            .upsert_reference_meta(&ref_asset_id_2, "concept", "Nahida", "Default", "old note")
            .unwrap();

        let model_v1 = engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "model-old-c1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Klee".into(),
                skin_name: "Default".into(),
                variant_name: "Main".into(),
                variant_work_dir: "D:/Klee".into(),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "old model".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: Some("2026-01-01T00:00:00Z".into()),
                files: vec![],
            })
            .unwrap();
        let model_asset_id = engine
            .db()
            .resolve_asset_ids(&model_v1.variant_id)
            .unwrap()
            .0;

        // Age every timestamp behind `since`
        let conn = engine.db().connection();
        for sql in [
            "UPDATE characters SET updated_at = '2026-01-01T00:00:00Z'",
            "UPDATE variants SET updated_at = '2026-01-01T00:00:00Z'",
            "UPDATE assets SET updated_at = '2026-01-01T00:00:00Z'",
            "UPDATE versions SET sync_updated_at = '2026-01-01T00:00:00Z'",
            "UPDATE refs SET updated_at = '2026-01-01T00:00:00Z'",
            "UPDATE reference_meta SET updated_at = '2026-01-01T00:00:00Z'",
        ] {
            conn.execute(sql, []).unwrap();
        }

        // Without include_all_references: old versions/refs/assets are skipped, reference_metas still populated sorted
        let plain_delta = engine
            .get_catalog_delta_since(Some("2026-06-01T00:00:00Z"), "nas-1", "NAS")
            .unwrap();
        assert!(plain_delta.versions.is_empty());
        assert!(plain_delta.refs.is_empty());
        assert!(plain_delta.assets.is_empty());
        let mut expected_meta_ids = vec![ref_asset_id.clone(), ref_asset_id_2.clone()];
        expected_meta_ids.sort();
        let actual_meta_ids: Vec<String> = plain_delta
            .reference_metas
            .iter()
            .map(|m| m.asset_id.clone())
            .collect();
        assert_eq!(actual_meta_ids, expected_meta_ids);

        // Updated reference_meta alone pulls its owning asset + ancestors even when include_all_references=false
        conn.execute(
            "UPDATE reference_meta SET updated_at = '2026-07-01T00:00:00Z' WHERE asset_id = ?1",
            params![ref_asset_id],
        )
        .unwrap();
        let meta_only_delta = engine
            .get_catalog_delta_since_with_options(
                Some("2026-06-01T00:00:00Z"),
                "nas-1",
                "NAS",
                false,
            )
            .unwrap();
        assert!(meta_only_delta.assets.iter().any(|a| a.id == ref_asset_id));
        assert!(!meta_only_delta.assets.iter().any(|a| a.id == ref_asset_id_2));
        assert!(!meta_only_delta.assets.iter().any(|a| a.id == model_asset_id));
        conn.execute(
            "UPDATE reference_meta SET updated_at = '2026-01-01T00:00:00Z'",
            [],
        )
        .unwrap();

        // With include_all_references=true: ALL old reference sets, versions, refs, pending files,
        // variants, characters, and reference_metas are returned while old model stays excluded
        let ref_delta = engine
            .get_catalog_delta_since_with_options(
                Some("2026-06-01T00:00:00Z"),
                "nas-1",
                "NAS",
                true,
            )
            .unwrap();
        assert!(ref_delta.versions.iter().any(|v| v.id == "ref-old-c1"));
        assert!(ref_delta.versions.iter().any(|v| v.id == "ref-old-c2"));
        assert!(!ref_delta.versions.iter().any(|v| v.id == "model-old-c1"));
        assert!(ref_delta.refs.iter().any(|r| r.asset_id == ref_asset_id));
        assert!(ref_delta.refs.iter().any(|r| r.asset_id == ref_asset_id_2));
        assert!(ref_delta.pending_files_by_commit.contains_key("ref-old-c1"));
        assert!(ref_delta.pending_files_by_commit.contains_key("ref-old-c2"));
        assert!(ref_delta.assets.iter().any(|a| a.id == ref_asset_id));
        assert!(ref_delta.assets.iter().any(|a| a.id == ref_asset_id_2));
        assert!(!ref_delta.assets.iter().any(|a| a.id == model_asset_id));
        assert!(ref_delta.variants.iter().any(|v| v.id == ref_v1.variant_id));
        assert!(ref_delta.variants.iter().any(|v| v.id == ref_v2.variant_id));
        assert!(ref_delta.characters.iter().any(|c| c.name == "Furina"));
        assert!(ref_delta.characters.iter().any(|c| c.name == "Nahida"));
        assert!(!ref_delta.characters.iter().any(|c| c.name == "Klee"));
        assert_eq!(ref_delta.reference_metas.len(), 2);
        let ref_delta_meta_ids: Vec<String> = ref_delta
            .reference_metas
            .iter()
            .map(|m| m.asset_id.clone())
            .collect();
        assert_eq!(ref_delta_meta_ids, expected_meta_ids);
    }

    #[test]
    fn list_evictable_blobs_lru_respects_protect_references_option() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let ref_tex_bytes = b"reference texture bytes not marked thumbnail".to_vec();
        let ref_tex_stored = engine
            .cas()
            .put_bytes(&ref_tex_bytes, Some("front.png"))
            .unwrap();
        let ref_thumb_bytes = b"reference thumbnail image bytes".to_vec();
        let ref_thumb_stored = engine
            .cas()
            .put_bytes(&ref_thumb_bytes, Some("thumb.png"))
            .unwrap();
        let shared_thumb_bytes = b"shared thumbnail used by ref and model".to_vec();
        let shared_thumb_stored = engine
            .cas()
            .put_bytes(&shared_thumb_bytes, Some("shared.png"))
            .unwrap();
        let model_bytes = b"model texture bytes evictable".to_vec();
        let model_stored = engine
            .cas()
            .put_bytes(&model_bytes, Some("body.png"))
            .unwrap();
        let model_thumb_bytes = b"model thumbnail bytes always protected".to_vec();
        let model_thumb_stored = engine
            .cas()
            .put_bytes(&model_thumb_bytes, Some("model_thumb.png"))
            .unwrap();

        for stored in [
            &ref_tex_stored,
            &ref_thumb_stored,
            &shared_thumb_stored,
            &model_stored,
            &model_thumb_stored,
        ] {
            engine
                .db()
                .ensure_blob_present(
                    &stored.blake3_hash,
                    stored.raw_size,
                    stored.stored_size,
                    stored.compression,
                )
                .unwrap();
            engine
                .touch_blob_lru(&stored.blake3_hash, Some(false))
                .unwrap();
        }

        engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "ref-lru-c1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Raiden".into(),
                skin_name: "Default".into(),
                variant_name: "Refs".into(),
                variant_work_dir: "D:/Refs/Raiden".into(),
                asset_kind: Some("reference".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "r1".into(),
                message: "ref sheet".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![
                    PlaceholderFileInput {
                        rel_path: "front.png".into(),
                        blake3_hash: ref_tex_stored.blake3_hash.clone(),
                        raw_size: ref_tex_stored.raw_size,
                        role: FileRole::Texture,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                    PlaceholderFileInput {
                        rel_path: "thumb.png".into(),
                        blake3_hash: ref_thumb_stored.blake3_hash.clone(),
                        raw_size: ref_thumb_stored.raw_size,
                        role: FileRole::Thumbnail,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                    PlaceholderFileInput {
                        rel_path: "shared.png".into(),
                        blake3_hash: shared_thumb_stored.blake3_hash.clone(),
                        raw_size: shared_thumb_stored.raw_size,
                        role: FileRole::Thumbnail,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                ],
            })
            .unwrap();
        engine.promote_remote_stub_commit("ref-lru-c1").unwrap();

        engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "model-lru-c1".into(),
                asset_id: None,
                variant_id: None,
                character_name: "Yae".into(),
                skin_name: "Default".into(),
                variant_name: "Main".into(),
                variant_work_dir: "D:/Yae".into(),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "model".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![
                    PlaceholderFileInput {
                        rel_path: "body.png".into(),
                        blake3_hash: model_stored.blake3_hash.clone(),
                        raw_size: model_stored.raw_size,
                        role: FileRole::Texture,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                    PlaceholderFileInput {
                        rel_path: "model_thumb.png".into(),
                        blake3_hash: model_thumb_stored.blake3_hash.clone(),
                        raw_size: model_thumb_stored.raw_size,
                        role: FileRole::Thumbnail,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                    PlaceholderFileInput {
                        rel_path: "shared.png".into(),
                        blake3_hash: shared_thumb_stored.blake3_hash.clone(),
                        raw_size: shared_thumb_stored.raw_size,
                        role: FileRole::Thumbnail,
                        layout: LayoutKind::WholeBlob,
                        chunks: vec![],
                    },
                ],
            })
            .unwrap();
        engine.promote_remote_stub_commit("model-lru-c1").unwrap();

        // Default & explicit protect_references=true protect all reference blobs (Texture & Thumbnail)
        // as well as model/shared thumbnails.
        let protected_default = engine
            .list_evictable_blobs_lru("edge-local", &[], &[])
            .unwrap();
        let protected_explicit = engine
            .list_evictable_blobs_lru_with_options("edge-local", &[], &[], true)
            .unwrap();
        assert_eq!(protected_default.len(), 1);
        assert_eq!(protected_default[0].blake3_hash, model_stored.blake3_hash);
        assert_eq!(protected_explicit.len(), 1);
        assert_eq!(protected_explicit[0].blake3_hash, model_stored.blake3_hash);

        // protect_references=false makes reference-only Texture and Thumbnail blobs evictable,
        // while model thumbnails and thumbnails shared with a model remain protected.
        let unprotected = engine
            .list_evictable_blobs_lru_with_options("edge-local", &[], &[], false)
            .unwrap();
        let hashes: HashSet<&str> = unprotected.iter().map(|e| e.blake3_hash.as_str()).collect();
        assert!(hashes.contains(ref_tex_stored.blake3_hash.as_str()));
        assert!(hashes.contains(ref_thumb_stored.blake3_hash.as_str()));
        assert!(hashes.contains(model_stored.blake3_hash.as_str()));
        assert!(!hashes.contains(model_thumb_stored.blake3_hash.as_str()));
        assert!(!hashes.contains(shared_thumb_stored.blake3_hash.as_str()));
    }

    #[test]
    fn delete_variant_prunes_empty_parents_records_tombstone_and_clears_on_recreate() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        // 1. Solo character/skin/variant: deleting variant prunes skin & character and records tombstone.
        let ch_solo = engine
            .db()
            .upsert_character("SoloChar", None, None, None)
            .unwrap();
        let sk_solo = engine
            .db()
            .upsert_skin(&ch_solo.id, "SoloSkin", None, None)
            .unwrap();
        let var_solo = engine
            .db()
            .upsert_variant(
                &sk_solo.id,
                "SoloVar",
                "models/solo",
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        engine.db().delete_variant(&var_solo.id, true).unwrap();
        assert!(engine.db().get_variant(&var_solo.id).is_err());
        let tree_after_solo = engine.get_library_tree().unwrap();
        assert!(!tree_after_solo.characters.iter().any(|c| c.id == ch_solo.id));
        assert!(engine
            .db()
            .list_deletion_tombstones("variant", None)
            .unwrap()
            .contains(&var_solo.id));

        let delta_all = engine
            .get_catalog_delta_since_with_options(None, "nas-1", "NAS", false)
            .unwrap();
        assert!(delta_all.deleted_variant_ids.contains(&var_solo.id));
        let delta_json = serde_json::to_value(&delta_all).unwrap();
        let emitted = delta_json["deletedVariantIds"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>();
        assert!(emitted.contains(&var_solo.id.as_str()));

        let delta_future = engine
            .get_catalog_delta_since_with_options(
                Some("2999-01-01T00:00:00Z"),
                "nas-1",
                "NAS",
                false,
            )
            .unwrap();
        assert!(delta_future.deleted_variant_ids.is_empty());

        // Backward compat: omitting deletedVariantIds deserializes to empty Vec.
        let mut legacy_json = delta_json;
        legacy_json.as_object_mut().unwrap().remove("deletedVariantIds");
        let parsed: CatalogDeltaSummary = serde_json::from_value(legacy_json).unwrap();
        assert!(parsed.deleted_variant_ids.is_empty());

        // 2. Sibling variants & skins are preserved; only empty skin is pruned.
        let ch_sib = engine
            .db()
            .upsert_character("SibChar", None, None, None)
            .unwrap();
        let sk_keep = engine
            .db()
            .upsert_skin(&ch_sib.id, "KeepSkin", None, None)
            .unwrap();
        let sk_drop = engine
            .db()
            .upsert_skin(&ch_sib.id, "DropSkin", None, None)
            .unwrap();
        let var_keep = engine
            .db()
            .upsert_variant(
                &sk_keep.id,
                "KeepVar",
                "models/keep",
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let var_drop = engine
            .db()
            .upsert_variant(
                &sk_keep.id,
                "DropVar",
                "models/drop",
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let var_skin_only = engine
            .db()
            .upsert_variant(
                &sk_drop.id,
                "SkinOnlyVar",
                "models/skin_only",
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();

        engine.db().delete_variant(&var_drop.id, true).unwrap();
        let tree_mid = engine.get_library_tree().unwrap();
        let sib_node = tree_mid
            .characters
            .iter()
            .find(|c| c.id == ch_sib.id)
            .unwrap();
        assert!(sib_node.skins.iter().any(|s| s.id == sk_keep.id));
        assert!(engine.db().get_variant(&var_keep.id).is_ok());

        engine.db().delete_variant(&var_skin_only.id, true).unwrap();
        let tree_end = engine.get_library_tree().unwrap();
        let sib_node_end = tree_end
            .characters
            .iter()
            .find(|c| c.id == ch_sib.id)
            .unwrap();
        assert!(!sib_node_end.skins.iter().any(|s| s.id == sk_drop.id));
        assert!(sib_node_end.skins.iter().any(|s| s.id == sk_keep.id));

        // 3. Re-creating via create_or_update_remote_stub_commit clears the old tombstone.
        engine
            .create_or_update_remote_stub_commit(RemoteStubCommitInput {
                commit_id: "recreated-c1".into(),
                asset_id: Some(var_solo.id.clone()),
                variant_id: None,
                character_name: "SoloChar".into(),
                skin_name: "SoloSkin".into(),
                variant_name: "SoloVar".into(),
                variant_work_dir: "models/solo".into(),
                asset_kind: Some("model".into()),
                variant_tags: vec![],
                branch_name: "main".into(),
                parent_commit_ids: vec![],
                version_label: "v1".into(),
                message: "recreated".into(),
                is_release: false,
                source_type: SourceType::Snapshot,
                source_ref: None,
                thumbnail_path: None,
                pmx_stats: None,
                origin_node_id: "nas-1".into(),
                origin_node_name: "NAS".into(),
                advance_branch_ref: true,
                created_at: None,
                files: vec![],
            })
            .unwrap();
        let tombstones_after = engine
            .db()
            .list_deletion_tombstones("variant", None)
            .unwrap();
        assert!(!tombstones_after.contains(&var_solo.id));
        assert!(tombstones_after.contains(&var_drop.id));
        assert!(tombstones_after.contains(&var_skin_only.id));

        // 4. record_tombstone = false leaves no tombstone.
        engine
            .db()
            .delete_variant_with_tombstone(&var_keep.id, true, false)
            .unwrap();
        assert!(engine.db().get_variant(&var_keep.id).is_err());
        assert!(!engine
            .db()
            .list_deletion_tombstones("variant", None)
            .unwrap()
            .contains(&var_keep.id));
    }

    #[test]
    fn ensure_synced_variant_and_insert_version_clear_tombstones_and_guard_live() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let (aid, vid) = engine
            .db()
            .ensure_synced_variant_with_id(Some("sync-v1"), "C1", "S1", "V1", "models/sync_v1")
            .unwrap();
        assert_eq!(aid, "sync-v1");
        assert_eq!(vid, "sync-v1");

        let ver = Version {
            id: "sync-c1".into(),
            variant_id: vid.clone(),
            parent_version_id: None,
            branch_name: "main".into(),
            version_label: "v1".into(),
            message: "initial".into(),
            is_release: false,
            source_type: SourceType::Snapshot,
            source_ref: None,
            thumbnail_path: None,
            total_raw_size: 0,
            total_stored_size: 0,
            file_count: 0,
            pmx_stats: None,
            created_at: Utc::now().to_rfc3339(),
            sync_state: CommitSyncState::Complete,
            origin_node_id: "nas-1".into(),
            origin_node_name: "NAS".into(),
            uploaded_files: 0,
            total_files: 0,
            uploaded_bytes: 0,
            total_bytes: 0,
            sync_updated_at: Utc::now().to_rfc3339(),
        };
        engine.db().insert_version(&ver).unwrap();

        // Deleting records both variant and commit tombstones.
        engine.db().delete_variant(&vid, true).unwrap();
        assert!(engine
            .db()
            .list_deletion_tombstones("variant", None)
            .unwrap()
            .contains(&vid));
        assert!(engine
            .db()
            .list_deletion_tombstones("commit", None)
            .unwrap()
            .contains(&ver.id));

        let delta = engine
            .get_catalog_delta_since_with_options(None, "nas-1", "NAS", false)
            .unwrap();
        assert!(delta.deleted_variant_ids.contains(&vid));
        assert!(delta.deleted_commit_ids.contains(&ver.id));
        let mut legacy_json = serde_json::to_value(&delta).unwrap();
        assert!(legacy_json.get("deletedCommitIds").is_some());
        legacy_json.as_object_mut().unwrap().remove("deletedCommitIds");
        let parsed_legacy: CatalogDeltaSummary = serde_json::from_value(legacy_json).unwrap();
        assert!(parsed_legacy.deleted_commit_ids.is_empty());

        // Re-creating via ensure_synced_variant_with_id clears the stale variant tombstone.
        engine
            .db()
            .ensure_synced_variant_with_id(Some("sync-v1"), "C1", "S1", "V1", "models/sync_v1")
            .unwrap();
        assert!(!engine
            .db()
            .list_deletion_tombstones("variant", None)
            .unwrap()
            .contains(&vid));

        // Even if a stale tombstone exists for a live variant or live commit, list_deletion_tombstones excludes it.
        engine.db().insert_version(&ver).unwrap();
        // insert_version itself cleared the commit tombstone:
        assert!(!engine
            .db()
            .list_deletion_tombstones("commit", None)
            .unwrap()
            .contains(&ver.id));

        let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
        engine
            .db()
            .connection()
            .execute(
                "INSERT INTO deletion_tombstones (entity_type, entity_id, deleted_at) VALUES ('variant', ?1, ?2)",
                params![vid, now],
            )
            .unwrap();
        engine
            .db()
            .connection()
            .execute(
                "INSERT INTO deletion_tombstones (entity_type, entity_id, deleted_at) VALUES ('commit', ?1, ?2)",
                params![ver.id, now],
            )
            .unwrap();
        let delta_live = engine
            .get_catalog_delta_since_with_options(None, "nas-1", "NAS", false)
            .unwrap();
        assert!(!delta_live.deleted_variant_ids.contains(&vid));
        assert!(!delta_live.deleted_commit_ids.contains(&ver.id));

        // upsert_variant_with_id must not collide with an existing assets.id whose legacy_variant_id is NULL.
        engine
            .db()
            .connection()
            .execute(
                "INSERT INTO assets (id, kind, name, legacy_variant_id, origin, status, created_at, updated_at)
                 VALUES ('colliding-id', 'model', 'OrphanAsset', NULL, 'sync', 'active', ?1, ?1)",
                params![now],
            )
            .unwrap();
        let ch = engine.db().upsert_character("C2", None, None, None).unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "S2", None, None).unwrap();
        let var_col = engine
            .db()
            .upsert_variant_with_id(
                Some("colliding-id"),
                &sk.id,
                "ColVar",
                "models/col_var",
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert_ne!(var_col.id, "colliding-id");
        assert!(engine.db().resolve_asset_ids(&var_col.id).is_ok());

        // list_variant_external_blockers catches asset-only media_tracks with NULL target_commit_id.
        let owner_var = engine
            .db()
            .upsert_variant(&sk.id, "OwnerVar", "models/owner", None, None, None, None, None)
            .unwrap();
        let owner_ver = Version {
            id: "owner-c1".into(),
            variant_id: owner_var.id.clone(),
            ..ver.clone()
        };
        engine.db().insert_version(&owner_ver).unwrap();
        let (target_aid, _) = engine.db().resolve_asset_ids(&var_col.id).unwrap();
        engine
            .db()
            .connection()
            .execute(
                "INSERT INTO media_tracks (id, project_commit_id, track_kind, track_name, target_asset_id, target_commit_id, metadata_json)
                 VALUES ('mt-1', ?1, 'prop', 'Track1', ?2, NULL, '{}')",
                params![owner_ver.id, target_aid],
            )
            .unwrap();
        let blockers = engine.db().list_variant_external_blockers(&var_col.id).unwrap();
        assert!(blockers.iter().any(|b| b.contains("演出轨道")));
        assert!(engine.db().delete_variant(&var_col.id, true).is_err());
    }

    #[test]
    fn deletion_tombstones_rfc3339_utc_comparison_and_character_cover_reseed() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let conn = engine.db().connection();
        for (id, ts) in [
            ("v-before", "2026-05-01T11:59:59.999999999Z"),
            ("v-earlier-plus8", "2026-05-01T19:59:59+08:00"),
            ("v-equal-plus8", "2026-05-01T20:00:00+08:00"),
            ("v-after-offset-frac", "2026-05-01T12:00:00.500000000+00:00"),
        ] {
            conn.execute(
                "INSERT INTO deletion_tombstones (entity_type, entity_id, deleted_at) VALUES ('variant', ?1, ?2)",
                params![id, ts],
            )
            .unwrap();
        }
        let filtered = engine
            .db()
            .list_deletion_tombstones("variant", Some("2026-05-01T12:00:00Z"))
            .unwrap();
        assert_eq!(filtered, vec!["v-equal-plus8", "v-after-offset-frac"]);

        // Surviving character cover_path is re-seeded from a sibling variant, then cleared if no sibling has a thumb.
        let ch = engine
            .db()
            .upsert_character("CoverChar", None, None, Some("thumbs/v1.png"))
            .unwrap();
        let sk = engine.db().upsert_skin(&ch.id, "Default", None, None).unwrap();
        let v1 = engine
            .db()
            .upsert_variant(
                &sk.id,
                "V1",
                "models/cover_v1",
                Some("thumbs/v1.png"),
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let v2 = engine
            .db()
            .upsert_variant(
                &sk.id,
                "V2",
                "models/cover_v2",
                Some("thumbs/v2.png"),
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let _v3 = engine
            .db()
            .upsert_variant(&sk.id, "V3", "models/cover_v3", None, None, None, None, None)
            .unwrap();

        engine.db().delete_variant(&v1.id, true).unwrap();
        let cover_after_v1: Option<String> = engine
            .db()
            .connection()
            .query_row(
                "SELECT cover_path FROM characters WHERE id = ?1",
                params![ch.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(cover_after_v1.as_deref(), Some("thumbs/v2.png"));

        engine.db().delete_variant(&v2.id, true).unwrap();
        let cover_after_v2: Option<String> = engine
            .db()
            .connection()
            .query_row(
                "SELECT cover_path FROM characters WHERE id = ?1",
                params![ch.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(cover_after_v2, None);
    }
}
