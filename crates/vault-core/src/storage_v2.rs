use crate::archive_reader::{
    is_archived_file_available, ArchivedFileHandle, ResolvedChunkSlice, VerifyScratch,
};
use crate::cas::{CasStore, StoredBlobInfo};
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{
    CompressionKind, DeleteVersionsInput, DeleteVersionsReport, GcV2Report, LayoutKind,
    ProtectedVersionInfo, ReclaimSummary, ReparentedCommitInfo, StorageEstimateRequest,
    StorageEstimateResponse, StorageStatsResponse, VersionDeletionCandidate,
};
use crate::versioning::SAFETY_BACKUP_BRANCH;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime};
use uuid::Uuid;
use vault_chunks::{encode_raw_chunk, stream_chunk_file, ChunkCodec, ChunkError, ChunkStrategy, ChunkingConfig};

/// Lock-free staged CAS artifact produced by `stage_file_with_chunking` before acquiring SQLite locks.
#[derive(Debug, Clone)]
pub enum StagedM3File {
    /// Exact `file_hash` was already verified present in the database/CAS before staging.
    AlreadyArchived { file_hash: String, raw_size: u64 },
    /// Stored as a whole blob in `<vault_root>/objects/`.
    WholeBlob(StoredBlobInfo),
    /// Stored as deduplicated chunks in `<vault_root>/chunks/` and byte-exact BLAKE3 verified.
    Chunked {
        file_hash: String,
        raw_size: u64,
        algorithm_id: String,
        unique_chunks: Vec<(String, u64, u64, CompressionKind)>,
        layout_chunks: Vec<(u32, u64, String, u64, u64, CompressionKind)>,
    },
}

impl StagedM3File {
    pub fn file_hash(&self) -> &str {
        match self {
            StagedM3File::AlreadyArchived { file_hash, .. } => file_hash,
            StagedM3File::WholeBlob(b) => &b.blake3_hash,
            StagedM3File::Chunked { file_hash, .. } => file_hash,
        }
    }

    pub fn raw_size(&self) -> u64 {
        match self {
            StagedM3File::AlreadyArchived { raw_size, .. } => *raw_size,
            StagedM3File::WholeBlob(b) => b.raw_size,
            StagedM3File::Chunked { raw_size, .. } => *raw_size,
        }
    }
}

/// Performs ALL heavy CPU/disk work (BLAKE3 hashing, M3 chunking, Zstd compression, atomic writes
/// to `objects/` or `chunks/`, and byte-exact reconstruction BLAKE3 verification) completely
/// WITHOUT holding a SQLite / `VaultEngine` lock.
pub fn stage_file_with_chunking(
    cas: &CasStore,
    source_path: &Path,
    config: &ChunkingConfig,
    known_archived_hashes: &HashSet<String>,
) -> VaultResult<StagedM3File> {
    let (file_hash, raw_size) = CasStore::hash_file(source_path)?;
    if known_archived_hashes.contains(&file_hash) {
        return Ok(StagedM3File::AlreadyArchived {
            file_hash,
            raw_size,
        });
    }
    if let Some((_path, compression, stored_size)) = cas.locate_existing_blob(&file_hash)? {
        return Ok(StagedM3File::WholeBlob(StoredBlobInfo {
            blake3_hash: file_hash,
            raw_size,
            stored_size,
            compression,
            deduplicated: true,
        }));
    }

    let mut chunk_meta_map: HashMap<String, (u64, u64, CompressionKind, std::path::PathBuf)> =
        HashMap::new();
    let mut unique_chunks: Vec<(String, u64, u64, CompressionKind)> = Vec::new();

    let streamed = stream_chunk_file(source_path, config, |chunk_hash, raw_slice, try_zstd, zstd_level| {
        let craw = raw_slice.len() as u64;
        if let Some((existing_path, existing_codec, existing_stored)) =
            cas.locate_existing_chunk(chunk_hash).map_err(|e| ChunkError::InvalidLayout(e.to_string()))?
        {
            unique_chunks.push((chunk_hash.to_string(), craw, existing_stored, existing_codec));
            chunk_meta_map.insert(
                chunk_hash.to_string(),
                (craw, existing_stored, existing_codec, existing_path),
            );
            return Ok(());
        }

        // Encode single chunk, persist atomically (no per-chunk sync_all() HDD barrier storm),
        // and immediately drop encoded payload before advancing to the next chunk.
        let ec = encode_raw_chunk(chunk_hash.to_string(), raw_slice, try_zstd, zstd_level)?;
        let codec = match ec.codec {
            ChunkCodec::Zstd => CompressionKind::Zstd,
            ChunkCodec::None => CompressionKind::None,
        };
        let shard_dir = cas
            .chunk_shard_dir(chunk_hash)
            .map_err(|e| ChunkError::InvalidLayout(e.to_string()))?;
        fs::create_dir_all(&shard_dir)?;
        let tmp = shard_dir.join(format!(
            ".tmp-chunk-{}-{}.{}",
            chunk_hash,
            Uuid::new_v4(),
            codec.file_ext()
        ));
        {
            let mut f = File::create(&tmp)?;
            f.write_all(&ec.payload)?;
            f.flush()?;
        }
        let final_path = cas
            .chunk_path(chunk_hash, codec)
            .map_err(|e| ChunkError::InvalidLayout(e.to_string()))?;
        if !final_path.exists() {
            if let Err(err) = fs::rename(&tmp, &final_path) {
                let _ = fs::remove_file(&tmp);
                if !final_path.exists() {
                    return Err(ChunkError::Io(err));
                }
            }
        } else {
            let _ = fs::remove_file(&tmp);
        }
        unique_chunks.push((chunk_hash.to_string(), ec.raw_size, ec.stored_size, codec));
        chunk_meta_map.insert(
            chunk_hash.to_string(),
            (ec.raw_size, ec.stored_size, codec, final_path),
        );
        Ok(())
    })
    .map_err(|e| VaultError::InvalidArgument(format!("Chunking failed: {e}")))?;

    match streamed.strategy {
        ChunkStrategy::WholeFileRaw | ChunkStrategy::WholeFileZstd => {
            let stored = cas.put_file(source_path)?;
            Ok(StagedM3File::WholeBlob(stored))
        }
        ChunkStrategy::ZstdFrameSplitter
        | ChunkStrategy::FastCdcZstd
        | ChunkStrategy::VmdFormatAware => {
            let mut layout_chunks = Vec::with_capacity(streamed.refs.len());
            let mut resolved_slices = Vec::with_capacity(streamed.refs.len());
            for r in &streamed.refs {
                let (craw, cstored, codec, path) =
                    chunk_meta_map
                        .get(&r.chunk_hash)
                        .cloned()
                        .ok_or_else(|| VaultError::CorruptChunk {
                            hash: r.chunk_hash.clone(),
                            reason: "Encoded chunk missing during layout persistence".to_string(),
                        })?;
                layout_chunks.push((
                    r.ordinal,
                    r.offset,
                    r.chunk_hash.clone(),
                    craw,
                    cstored,
                    codec,
                ));
                resolved_slices.push(ResolvedChunkSlice {
                    ordinal: r.ordinal,
                    offset: r.offset,
                    raw_size: craw,
                    chunk_hash: r.chunk_hash.clone(),
                    path,
                    codec,
                });
            }

            // Single-pass byte-exact reconstruction BLAKE3 verification completely lock-free!
            let handle = ArchivedFileHandle::from_resolved_chunks(
                streamed.file_hash.clone(),
                streamed.raw_size,
                resolved_slices,
            );
            let mut scratch = VerifyScratch::new();
            let (reconstructed_len, reconstructed_hash) = handle.verify_with_scratch(&mut scratch)?;
            if reconstructed_len != streamed.raw_size || reconstructed_hash != streamed.file_hash {
                return Err(VaultError::IntegrityMismatch {
                    hash: streamed.file_hash,
                    actual: reconstructed_hash,
                });
            }

            Ok(StagedM3File::Chunked {
                file_hash: streamed.file_hash,
                raw_size: streamed.raw_size,
                algorithm_id: streamed.algorithm_id,
                unique_chunks,
                layout_chunks,
            })
        }
    }
}

/// Convenience lock-free staging helper using default M3 chunking config.
pub fn stage_file_default_chunked(
    cas: &CasStore,
    source_path: &Path,
    known_archived_hashes: &HashSet<String>,
) -> VaultResult<StagedM3File> {
    stage_file_with_chunking(
        cas,
        source_path,
        &ChunkingConfig::default(),
        known_archived_hashes,
    )
}

/// Persists metadata for a pre-staged `StagedM3File` into SQLite (pure fast metadata writes, 0 disk I/O).
/// Returns `(file_hash, raw_size, incremental_stored_bytes)`.
pub fn commit_staged_m3_file(
    db: &VaultDb,
    staged: &StagedM3File,
) -> VaultResult<(String, u64, u64)> {
    match staged {
        StagedM3File::AlreadyArchived {
            file_hash,
            raw_size,
        } => Ok((file_hash.clone(), *raw_size, 0)),
        StagedM3File::WholeBlob(stored) => {
            let existed = db.ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )?;
            let inc = if existed { 0 } else { stored.stored_size };
            Ok((stored.blake3_hash.clone(), stored.raw_size, inc))
        }
        StagedM3File::Chunked {
            file_hash,
            raw_size,
            algorithm_id,
            unique_chunks,
            layout_chunks,
        } => {
            let mut inc_stored: u64 = 0;
            for (chunk_hash, craw, cstored, codec) in unique_chunks {
                let existed = db.ensure_chunk_present(chunk_hash, *craw, *cstored, *codec)?;
                if !existed {
                    inc_stored += *cstored;
                }
            }
            db.record_chunked_file_layout(file_hash, *raw_size, algorithm_id, layout_chunks)?;
            Ok((file_hash.clone(), *raw_size, inc_stored))
        }
    }
}

/// Stores a file on disk into CAS choosing the optimal M3 layout via `vault-chunks`:
/// - `WholeFileRaw` / `WholeFileZstd` -> sharded `objects/` (zero overhead for PNG/JPG/small files)
/// - `ZstdFrameSplitter` / `FastCdcZstd` / `VmdFormatAware` -> sharded `chunks/` + `file_layouts` + `file_chunks`
/// Verifies full byte-exact reconstruction BLAKE3 before returning!
/// Returns `(file_hash, raw_size, incremental_stored_bytes)`.
pub fn store_file_with_chunking(
    db: &VaultDb,
    cas: &CasStore,
    source_path: &Path,
    config: &ChunkingConfig,
) -> VaultResult<(String, u64, u64)> {
    // Fast-path exact whole-file dedup (G1): if this exact file_hash is already stored & readable in CAS, 0 bytes added!
    let (file_hash, raw_size) = CasStore::hash_file(source_path)?;
    if is_archived_file_available(db, cas, &file_hash) {
        return Ok((file_hash, raw_size, 0));
    }

    let empty = HashSet::new();
    let staged = stage_file_with_chunking(cas, source_path, config, &empty)?;
    commit_staged_m3_file(db, &staged)
}

/// Convenience helper using default M3 chunking config (ZstdFrameSplitter for `.blend`, FastCDC+Zstd3 for `>=1 MiB` `.pmx`/`.blend`, whole-file raw for `.png`/etc.).
pub fn store_file_default_chunked(
    db: &VaultDb,
    cas: &CasStore,
    source_path: &Path,
) -> VaultResult<(String, u64, u64)> {
    store_file_with_chunking(db, cas, source_path, &ChunkingConfig::default())
}

/// Computes pure SQLite M3G storage aggregates (0 filesystem directory walks).
/// Pair with `finalize_storage_stats_disk_usage` outside any engine lock.
pub fn compute_storage_stats_db_part(db: &VaultDb) -> VaultResult<StorageStatsResponse> {
    let conn = db.connection();

    let (total_logical, total_files): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(raw_size), 0), COUNT(*) FROM version_files",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    let (global_unique_files_bytes, unique_files): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(u.raw_size), 0), COUNT(*) FROM (
            SELECT blake3_hash, MAX(raw_size) AS raw_size
            FROM version_files
            GROUP BY blake3_hash
         ) u",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    let per_character_breakdown = db.list_character_storage_breakdowns()?;
    let per_character_unique_bytes: u64 = per_character_breakdown
        .iter()
        .map(|c| c.unique_file_bytes)
        .sum();

    let global_unique_file_bytes = global_unique_files_bytes.max(0) as u64;
    let cross_character_saved_bytes =
        per_character_unique_bytes.saturating_sub(global_unique_file_bytes);

    let (whole_blob_stored, whole_blob_files): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(stored_size), 0), COUNT(*) FROM blobs WHERE compression != 'chunked'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    let (chunk_raw_sum, chunk_stored_sum, unique_chunks): (i64, i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(raw_size), 0), COALESCE(SUM(stored_size), 0), COUNT(*) FROM chunks",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;

    let chunked_files: i64 = conn.query_row(
        "SELECT COUNT(*) FROM file_layouts WHERE layout_kind = 'chunked'",
        [],
        |row| row.get(0),
    )?;

    let whole_blob_stored_bytes = whole_blob_stored.max(0) as u64;
    let chunked_stored_bytes = chunk_stored_sum.max(0) as u64;
    let compressed_payload_bytes = whole_blob_stored_bytes + chunked_stored_bytes;

    // Global unique chunk raw bytes = raw bytes of unique chunks + raw bytes of unique whole-blob files
    let whole_blob_raw_sum: i64 = conn.query_row(
        "SELECT COALESCE(SUM(raw_size), 0) FROM blobs WHERE compression != 'chunked'",
        [],
        |row| row.get(0),
    )?;
    let global_unique_chunk_raw_bytes =
        (chunk_raw_sum.max(0) as u64) + (whole_blob_raw_sum.max(0) as u64);

    let total_logical_bytes = total_logical.max(0) as u64;
    let dedup_ratio = if total_logical_bytes > 0 {
        total_logical_bytes.saturating_sub(compressed_payload_bytes) as f64
            / total_logical_bytes as f64
    } else {
        0.0
    };

    Ok(StorageStatsResponse {
        total_logical_bytes,
        per_character_unique_bytes,
        global_unique_file_bytes,
        cross_character_saved_bytes,
        global_unique_chunk_raw_bytes,
        compressed_payload_bytes,
        whole_blob_stored_bytes,
        chunked_stored_bytes,
        db_bytes: 0,
        cache_bytes: 0,
        exports_bytes: 0,
        total_vault_disk_bytes: compressed_payload_bytes,
        total_files: total_files.max(0) as u64,
        unique_files: unique_files.max(0) as u64,
        unique_chunks: unique_chunks.max(0) as u64,
        whole_blob_files: whole_blob_files.max(0) as u64,
        chunked_files: chunked_files.max(0) as u64,
        dedup_ratio,
        per_character_breakdown,
        note: "逻辑总量不等于删除可释放空间；跨角色共享数据块仅物理存储一份。".to_string(),
    })
}

/// Fills in disk-walked DB, cache, and exports sizes completely lock-free.
pub fn finalize_storage_stats_disk_usage(
    mut stats: StorageStatsResponse,
    cas: &CasStore,
) -> StorageStatsResponse {
    let db_bytes = file_size_if_exists(&cas.db_path())
        + file_size_if_exists(&cas.vault_root().join("vault.db-wal"))
        + file_size_if_exists(&cas.vault_root().join("vault.db-shm"));
    let cache_bytes = dir_size_recursive(&cas.cache_dir());
    let exports_bytes = dir_size_recursive(&cas.exports_dir());
    stats.db_bytes = db_bytes;
    stats.cache_bytes = cache_bytes;
    stats.exports_bytes = exports_bytes;
    stats.total_vault_disk_bytes =
        stats.compressed_payload_bytes + db_bytes + cache_bytes + exports_bytes;
    stats
}

/// Computes exact M3G storage breakdown separating:
/// - Total logical size across all version_files
/// - Sum of per-character unique file sizes
/// - Global unique file payload size (deduped across all characters)
/// - Cross-character extra savings (= per_character_unique_sum - global_unique_file_bytes)
/// - Global unique chunk raw size & compressed payload size (whole blobs + chunks)
/// - SQLite DB, thumbnail cache, and export staging disk sizes
pub fn compute_storage_stats(db: &VaultDb, cas: &CasStore) -> VaultResult<StorageStatsResponse> {
    let stats = compute_storage_stats_db_part(db)?;
    Ok(finalize_storage_stats_disk_usage(stats, cas))
}

/// Estimates how many bytes of a proposed file list or commit set are already deduplicated in this vault.
pub fn estimate_storage(
    db: &VaultDb,
    cas: &CasStore,
    req: &StorageEstimateRequest,
) -> VaultResult<StorageEstimateResponse> {
    let mut total_logical_bytes: u64 = 0;
    let mut already_stored_bytes: u64 = 0;
    let mut new_bytes_to_upload: u64 = 0;
    let mut already_existing_files: u64 = 0;
    let mut missing_files: u64 = 0;
    let mut already_existing_chunks: u64 = 0;
    let mut missing_chunks: u64 = 0;

    let mut seen_files: HashSet<String> = HashSet::new();
    let mut seen_chunks: HashSet<String> = HashSet::new();

    for f in &req.files {
        let h = f.blake3_hash.trim().to_ascii_lowercase();
        total_logical_bytes += f.raw_size;
        if !h.is_empty() && seen_files.insert(h.clone()) {
            if is_archived_file_available(db, cas, &h) {
                already_existing_files += 1;
                already_stored_bytes += f.raw_size;
            } else {
                missing_files += 1;
                new_bytes_to_upload += f.raw_size;
            }
        } else {
            already_stored_bytes += f.raw_size;
        }

        for ch in &f.chunk_hashes {
            let ch_lower = ch.trim().to_ascii_lowercase();
            if ch_lower.is_empty() || !seen_chunks.insert(ch_lower.clone()) {
                continue;
            }
            if cas.locate_existing_chunk(&ch_lower)?.is_some() {
                already_existing_chunks += 1;
            } else {
                missing_chunks += 1;
            }
        }
    }

    for cid in &req.commit_ids {
        if let Ok(vfiles) = db.list_version_files(cid) {
            for vf in vfiles {
                total_logical_bytes += vf.raw_size;
                if seen_files.insert(vf.blake3_hash.clone()) {
                    if is_archived_file_available(db, cas, &vf.blake3_hash) {
                        already_existing_files += 1;
                        already_stored_bytes += vf.raw_size;
                    } else {
                        missing_files += 1;
                        new_bytes_to_upload += vf.raw_size;
                    }
                } else {
                    already_stored_bytes += vf.raw_size;
                }
            }
        }
    }

    Ok(StorageEstimateResponse {
        total_logical_bytes,
        already_stored_bytes,
        new_bytes_to_upload,
        already_existing_files,
        missing_files,
        already_existing_chunks,
        missing_chunks,
    })
}

/// Grace window for deleting untracked disk-only files AND recently uploaded unreferenced DB
/// blobs/chunks/thumbnails so GC/sweep never races with an in-flight upload or lock-free staging write.
pub const ORPHAN_DISK_GRACE: Duration = Duration::from_secs(10 * 60);

/// TTL for temporary download archives in `exports/dl-*`, matching `ReadyDownloadArtifact` (2h).
const EXPIRED_EXPORT_TTL: Duration = Duration::from_secs(2 * 60 * 60);

fn is_rfc3339_within_grace(created_at: &str, grace: Duration) -> bool {
    if grace.is_zero() {
        return false;
    }
    let Ok(dt) = chrono::DateTime::parse_from_rfc3339(created_at) else {
        return false;
    };
    let age_secs = chrono::Utc::now()
        .signed_duration_since(dt.with_timezone(&chrono::Utc))
        .num_seconds();
    age_secs < grace.as_secs() as i64
}

fn is_blob_file_within_grace(cas: &CasStore, hash: &str, now: SystemTime, grace: Duration) -> bool {
    if grace.is_zero() {
        return false;
    }
    if let Ok(Some((path, _, _))) = cas.locate_existing_blob(hash) {
        if let Ok(meta) = fs::metadata(path) {
            return !is_older_than(&meta, now, grace);
        }
    }
    false
}

fn is_chunk_file_within_grace(
    cas: &CasStore,
    hash: &str,
    now: SystemTime,
    grace: Duration,
) -> bool {
    if grace.is_zero() {
        return false;
    }
    if let Ok(Some((path, _, _))) = cas.locate_existing_chunk(hash) {
        if let Ok(meta) = fs::metadata(path) {
            return !is_older_than(&meta, now, grace);
        }
    }
    false
}

/// Safely reclaims unreferenced blobs and chunks WITHOUT deleting any existing commits/versions.
/// Protects every file/chunk referenced by ANY surviving `version_files` row (across all assets),
/// any local `shelves` payload, any active job `leases`, any in-flight `pinned_hashes`, and any
/// recently uploaded unreferenced blob/chunk within `in_flight_grace` (unless explicitly released
/// by a version/variant deletion in the same operation and not pinned).
pub fn sweep_unreferenced_storage(db: &VaultDb, cas: &CasStore) -> VaultResult<ReclaimSummary> {
    sweep_unreferenced_storage_with_options(db, cas, &HashSet::new(), None, Duration::ZERO)
}

pub fn sweep_unreferenced_storage_with_options(
    db: &VaultDb,
    cas: &CasStore,
    pinned_hashes: &HashSet<String>,
    explicitly_released_files: Option<&HashSet<String>>,
    in_flight_grace: Duration,
) -> VaultResult<ReclaimSummary> {
    let mut protected_files: HashSet<String> = HashSet::new();
    for h in pinned_hashes {
        protected_files.insert(h.to_ascii_lowercase());
    }

    // 1. All files referenced by ANY surviving version across ALL assets
    {
        let mut stmt = db
            .connection()
            .prepare("SELECT DISTINCT blake3_hash FROM version_files")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for r in rows {
            protected_files.insert(r?);
        }
    }

    // 2. All files directly stored in local shelves
    for sh in db.list_shelves(None)? {
        for f in sh.files {
            if !f.blake3_hash.is_empty() {
                protected_files.insert(f.blake3_hash);
            }
        }
    }

    // 3. All files referenced by active job leases
    for lease in db.list_active_leases()? {
        if let Some(fh) = lease.file_hash {
            if !fh.is_empty() {
                protected_files.insert(fh);
            }
        }
        if let Some(cid) = lease.commit_id {
            if let Ok(vfiles) = db.list_version_files(&cid) {
                for vf in vfiles {
                    protected_files.insert(vf.blake3_hash);
                }
            }
        }
    }

    // 3b. Skill & Lesson Hub revision attachments
    if let Ok(skill_hashes) = db.list_all_skill_protected_blob_hashes() {
        protected_files.extend(skill_hashes);
    }

    // 3b2. Tool & Plugin Bundle revision files
    protected_files.extend(db.list_tool_bundle_referenced_hashes()?);

    // 3b3. Production Project revision files (active non-deleted projects)
    protected_files.extend(db.list_project_referenced_hashes()?);

    // 3c. Pending placeholder / uploading commits and any already-uploaded blobs/chunks
    let mut pending_protected_chunks: HashSet<String> = HashSet::new();
    if let Ok((_, pending_blobs, pending_chunks)) = db.list_pending_commit_protected_hashes() {
        protected_files.extend(pending_blobs);
        pending_protected_chunks.extend(pending_chunks);
    }

    let now_sys = SystemTime::now();

    // 4. Protect live Blender 3D preview GLB sidecars whose source `.blend` is protected;
    //    clean up dead sidecar rows outside the grace window (or explicitly released).
    let mut released_preview_glbs: HashSet<String> = HashSet::new();
    for preview in db.list_all_blob_preview_glbs()? {
        if protected_files.contains(&preview.source_blake3_hash) {
            if !preview.glb_blake3_hash.is_empty() {
                protected_files.insert(preview.glb_blake3_hash);
            }
            continue;
        }
        let source_explicitly_released = explicitly_released_files
            .map(|set| set.contains(&preview.source_blake3_hash))
            .unwrap_or(false);
        let within_grace = !source_explicitly_released
            && (is_rfc3339_within_grace(&preview.created_at, in_flight_grace)
                || is_blob_file_within_grace(cas, &preview.glb_blake3_hash, now_sys, in_flight_grace));
        if within_grace {
            if !preview.glb_blake3_hash.is_empty() {
                protected_files.insert(preview.glb_blake3_hash);
            }
            continue;
        }
        let source_still_used: i64 = db.connection().query_row(
            "SELECT COUNT(*) FROM version_files WHERE blake3_hash = ?1",
            rusqlite::params![preview.source_blake3_hash],
            |row| row.get(0),
        )?;
        if source_still_used > 0 {
            if !preview.glb_blake3_hash.is_empty() {
                protected_files.insert(preview.glb_blake3_hash);
            }
            continue;
        }
        let _ = db.delete_blob_preview_glb(&preview.source_blake3_hash);
        if source_explicitly_released && !preview.glb_blake3_hash.is_empty() {
            released_preview_glbs.insert(preview.glb_blake3_hash);
        }
    }

    let all_blobs = db.list_blobs()?;
    let all_layouts = db.list_all_file_layouts()?;
    // Also protect any `legacy_blob_hash` backing a protected `file_hash`
    for fl in &all_layouts {
        if protected_files.contains(&fl.file_hash) {
            if let Some(ref legacy) = fl.legacy_blob_hash {
                if !legacy.is_empty() {
                    protected_files.insert(legacy.clone());
                }
            }
        }
    }
    let layout_map: HashMap<String, LayoutKind> = all_layouts
        .iter()
        .map(|l| (l.file_hash.clone(), l.layout_kind))
        .collect();

    let mut released_chunk_hashes: HashSet<String> = HashSet::new();
    let mut removed_blobs: u64 = 0;
    let mut removed_chunks: u64 = 0;
    let mut reclaimed_bytes: u64 = 0;
    let mut removed_hashes: HashSet<String> = HashSet::new();

    for b in all_blobs {
        if protected_files.contains(&b.blake3_hash) {
            continue;
        }
        let explicitly_released = explicitly_released_files
            .map(|set| set.contains(&b.blake3_hash))
            .unwrap_or(false)
            || released_preview_glbs.contains(&b.blake3_hash);
        if !explicitly_released
            && (is_rfc3339_within_grace(&b.created_at, in_flight_grace)
                || is_blob_file_within_grace(cas, &b.blake3_hash, now_sys, in_flight_grace))
        {
            continue;
        }
        let still_used: i64 = db.connection().query_row(
            "SELECT COUNT(*) FROM version_files WHERE blake3_hash = ?1",
            rusqlite::params![b.blake3_hash],
            |row| row.get(0),
        )?;
        if still_used > 0 {
            continue;
        }
        let kind = layout_map
            .get(&b.blake3_hash)
            .copied()
            .unwrap_or(LayoutKind::WholeBlob);
        if kind == LayoutKind::Chunked {
            if let Ok(chunks) = db.list_file_chunks(&b.blake3_hash) {
                for cr in chunks {
                    released_chunk_hashes.insert(cr.chunk_hash);
                }
            }
        } else {
            let freed = cas.remove_blob_files(&b.blake3_hash)?;
            reclaimed_bytes += if freed > 0 { freed } else { b.stored_size };
        }
        db.delete_file_layout_and_chunks(&b.blake3_hash)?;
        let _ = db.delete_analysis_and_compat_for_hash(&b.blake3_hash);
        removed_hashes.insert(b.blake3_hash);
        removed_blobs += 1;
    }

    // Also sweep any orphan file_layouts rows missing a blobs row
    for fl in all_layouts {
        if !protected_files.contains(&fl.file_hash) && !removed_hashes.contains(&fl.file_hash) {
            let explicitly_released = explicitly_released_files
                .map(|set| set.contains(&fl.file_hash))
                .unwrap_or(false);
            if !explicitly_released && is_rfc3339_within_grace(&fl.created_at, in_flight_grace) {
                continue;
            }
            let still_used: i64 = db.connection().query_row(
                "SELECT COUNT(*) FROM version_files WHERE blake3_hash = ?1",
                rusqlite::params![fl.file_hash],
                |row| row.get(0),
            )?;
            if still_used == 0 {
                if let Ok(chunks) = db.list_file_chunks(&fl.file_hash) {
                    for cr in chunks {
                        released_chunk_hashes.insert(cr.chunk_hash);
                    }
                }
                let _ = db.delete_file_layout_and_chunks(&fl.file_hash);
                let _ = db.delete_analysis_and_compat_for_hash(&fl.file_hash);
            }
        }
    }

    // Collect all chunks still referenced by any remaining file_chunks row, pending commits, or pinned in-flight
    let mut live_chunks: HashSet<String> = HashSet::new();
    for h in pinned_hashes {
        live_chunks.insert(h.to_ascii_lowercase());
    }
    live_chunks.extend(pending_protected_chunks);
    {
        let mut stmt = db
            .connection()
            .prepare("SELECT DISTINCT chunk_hash FROM file_chunks")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for r in rows {
            live_chunks.insert(r?);
        }
    }

    for c in db.list_chunks()? {
        if live_chunks.contains(&c.chunk_hash) {
            continue;
        }
        let explicitly_released = released_chunk_hashes.contains(&c.chunk_hash);
        if !explicitly_released
            && (is_rfc3339_within_grace(&c.created_at, in_flight_grace)
                || is_chunk_file_within_grace(cas, &c.chunk_hash, now_sys, in_flight_grace))
        {
            continue;
        }
        let still_used: i64 = db.connection().query_row(
            "SELECT COUNT(*) FROM file_chunks WHERE chunk_hash = ?1",
            rusqlite::params![c.chunk_hash],
            |row| row.get(0),
        )?;
        if still_used > 0 {
            continue;
        }
        let freed = cas.remove_chunk_file(&c.chunk_hash)?;
        db.delete_chunk_record(&c.chunk_hash)?;
        removed_chunks += 1;
        reclaimed_bytes += if freed > 0 { freed } else { c.stored_size };
    }

    let _ = db.recompute_blob_ref_counts();
    let _ = db.recompute_chunk_ref_counts();
    if removed_blobs > 0 || removed_chunks > 0 {
        db.checkpoint_wal_truncate();
    }

    Ok(ReclaimSummary {
        removed_blobs,
        removed_chunks,
        reclaimed_bytes,
    })
}

/// Selective historical version deletion with full reference protection, DAG parent splicing,
/// dry-run storage reclamation preview, and safe unreferenced storage sweep.
pub fn delete_history_versions(
    db: &VaultDb,
    cas: &CasStore,
    input: &DeleteVersionsInput,
) -> VaultResult<DeleteVersionsReport> {
    delete_history_versions_with_pins(db, cas, input, &HashSet::new())
}

pub fn delete_history_versions_with_pins(
    db: &VaultDb,
    cas: &CasStore,
    input: &DeleteVersionsInput,
    pinned_hashes: &HashSet<String>,
) -> VaultResult<DeleteVersionsReport> {
    let (asset_id, variant_id) = crate::v2_engine::resolve_asset_and_variant(db, &input.asset_id)?;
    let variant = db.get_variant(&variant_id)?;
    let all_asset_versions = db.list_versions(&variant_id)?;
    let version_by_id: HashMap<String, crate::models::Version> = all_asset_versions
        .iter()
        .cloned()
        .map(|v| (v.id.clone(), v))
        .collect();

    // Deduplicate requested IDs preserving caller order
    let mut requested_ids: Vec<String> = Vec::new();
    let mut seen_req: HashSet<String> = HashSet::new();
    for raw_id in &input.version_ids {
        let trimmed = raw_id.trim();
        if !trimmed.is_empty() && seen_req.insert(trimmed.to_string()) {
            requested_ids.push(trimmed.to_string());
        }
    }
    if requested_ids.is_empty() {
        return Err(VaultError::InvalidArgument(
            "请至少选择一个要删除的历史版本".to_string(),
        ));
    }

    for vid in &requested_ids {
        if !version_by_id.contains_key(vid) {
            return Err(VaultError::NotFound(format!(
                "Version {vid} does not belong to asset {asset_id}"
            )));
        }
    }

    let mut deletable_versions: Vec<crate::models::Version> = Vec::new();
    let mut protected: Vec<ProtectedVersionInfo> = Vec::new();

    for vid in &requested_ids {
        let v = &version_by_id[vid];
        let reasons = db.list_commit_protection_reasons(&asset_id, &variant, v)?;
        if reasons.is_empty() {
            deletable_versions.push(v.clone());
        } else {
            protected.push(ProtectedVersionInfo {
                version_id: v.id.clone(),
                version_label: v.version_label.clone(),
                branch_name: v.branch_name.clone(),
                reasons,
            });
        }
    }

    // Never allow history pruning to wipe every version of an asset; keep at least the newest version.
    if !deletable_versions.is_empty() && deletable_versions.len() == all_asset_versions.len() {
        if let Some(newest) = all_asset_versions.first() {
            if let Some(pos) = deletable_versions.iter().position(|v| v.id == newest.id) {
                let keep = deletable_versions.remove(pos);
                protected.push(ProtectedVersionInfo {
                    version_id: keep.id,
                    version_label: keep.version_label,
                    branch_name: keep.branch_name,
                    reasons: vec![
                        "资产至少需保留 1 个版本（如需整体移除请使用删除资产功能）".to_string(),
                    ],
                });
            }
        }
    }

    let deletable_id_set: HashSet<String> =
        deletable_versions.iter().map(|v| v.id.clone()).collect();

    // Compute DAG parent splicing for surviving commits whose parent(s) are being deleted
    let mut parents_map: HashMap<String, Vec<String>> =
        HashMap::with_capacity(all_asset_versions.len());
    for v in &all_asset_versions {
        parents_map.insert(v.id.clone(), db.list_commit_parents(&v.id)?);
    }

    let mut reparented_commits: Vec<ReparentedCommitInfo> = Vec::new();
    for v in &all_asset_versions {
        if deletable_id_set.contains(&v.id) {
            continue;
        }
        let old_parents = parents_map.get(&v.id).cloned().unwrap_or_default();
        if old_parents.iter().any(|p| deletable_id_set.contains(p)) {
            let new_parents =
                resolve_surviving_ancestors(&v.id, &old_parents, &deletable_id_set, &parents_map);
            reparented_commits.push(ReparentedCommitInfo {
                commit_id: v.id.clone(),
                version_label: v.version_label.clone(),
                old_parents,
                new_parents,
            });
        }
    }

    // Collect direct non-version file protections (shelves + active leases + in-flight upload pins)
    let mut direct_protected_files: HashSet<String> = HashSet::new();
    for h in pinned_hashes {
        direct_protected_files.insert(h.to_ascii_lowercase());
    }
    for sh in db.list_shelves(None)? {
        for f in sh.files {
            if !f.blake3_hash.is_empty() {
                direct_protected_files.insert(f.blake3_hash);
            }
        }
    }
    for lease in db.list_active_leases()? {
        if let Some(fh) = lease.file_hash {
            if !fh.is_empty() {
                direct_protected_files.insert(fh);
            }
        }
    }
    if let Ok(skill_hashes) = db.list_all_skill_protected_blob_hashes() {
        direct_protected_files.extend(skill_hashes);
    }
    direct_protected_files.extend(db.list_tool_bundle_referenced_hashes()?);
    direct_protected_files.extend(db.list_project_referenced_hashes()?);
    if let Ok((_, pending_blobs, _)) = db.list_pending_commit_protected_hashes() {
        direct_protected_files.extend(pending_blobs);
    }

    // Gather file hashes per deletable version
    let mut files_by_ver: HashMap<String, Vec<crate::models::VersionFile>> =
        HashMap::with_capacity(deletable_versions.len());
    let mut candidate_file_hashes: HashSet<String> = HashSet::new();
    let mut hash_version_freq_in_batch: HashMap<String, usize> = HashMap::new();

    for v in &deletable_versions {
        let vfiles = db.list_version_files(&v.id)?;
        let mut uniq_in_v: HashSet<String> = HashSet::new();
        for vf in &vfiles {
            if uniq_in_v.insert(vf.blake3_hash.clone()) {
                candidate_file_hashes.insert(vf.blake3_hash.clone());
                *hash_version_freq_in_batch
                    .entry(vf.blake3_hash.clone())
                    .or_insert(0) += 1;
            }
        }
        files_by_ver.insert(v.id.clone(), vfiles);
    }

    // Classify each candidate file hash: exclusive to deletable set vs shared with surviving versions/shelves/leases
    let mut exclusive_file_hashes: HashSet<String> = HashSet::new();
    let mut shared_protected_files: u64 = 0;

    let mut stmt_ver_holders = db
        .connection()
        .prepare("SELECT DISTINCT version_id FROM version_files WHERE blake3_hash = ?1")?;

    for fh in &candidate_file_hashes {
        if direct_protected_files.contains(fh) {
            shared_protected_files += 1;
            continue;
        }
        let holders: Vec<String> = stmt_ver_holders
            .query_map(rusqlite::params![fh], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let used_by_survivor = holders.iter().any(|vid| !deletable_id_set.contains(vid));
        if used_by_survivor {
            shared_protected_files += 1;
        } else {
            exclusive_file_hashes.insert(fh.clone());
        }
    }
    drop(stmt_ver_holders);

    // Load blob + layout metadata for exclusive file hashes to compute exact reclaimable bytes
    let mut blob_size_by_hash: HashMap<String, u64> = HashMap::new();
    let mut reclaimable_blobs: u64 = 0;
    let mut estimated_reclaimable_bytes: u64 = 0;
    let mut candidate_chunk_hashes: HashSet<String> = HashSet::new();

    for fh in &exclusive_file_hashes {
        let layout_kind = db
            .get_file_layout(fh)?
            .map(|l| l.layout_kind)
            .unwrap_or(LayoutKind::WholeBlob);
        if layout_kind == LayoutKind::Chunked {
            reclaimable_blobs += 1;
            for cr in db.list_file_chunks(fh)? {
                candidate_chunk_hashes.insert(cr.chunk_hash);
            }
        } else if let Some(b) = db.get_blob(fh)? {
            reclaimable_blobs += 1;
            estimated_reclaimable_bytes += b.stored_size;
            blob_size_by_hash.insert(fh.clone(), b.stored_size);
        }
    }

    let mut reclaimable_chunks: u64 = 0;
    let mut shared_protected_chunks: u64 = 0;
    let mut exclusive_chunk_sizes: HashMap<String, u64> = HashMap::new();

    if !candidate_chunk_hashes.is_empty() {
        let mut stmt_chunk_holders = db
            .connection()
            .prepare("SELECT DISTINCT file_hash FROM file_chunks WHERE chunk_hash = ?1")?;
        for ch in &candidate_chunk_hashes {
            let holders: Vec<String> = stmt_chunk_holders
                .query_map(rusqlite::params![ch], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            let used_by_survivor_file = holders
                .iter()
                .any(|fh| !exclusive_file_hashes.contains(fh));
            if used_by_survivor_file {
                shared_protected_chunks += 1;
            } else if let Some(chunk_rec) = db.get_chunk(ch)? {
                reclaimable_chunks += 1;
                estimated_reclaimable_bytes += chunk_rec.stored_size;
                exclusive_chunk_sizes.insert(ch.clone(), chunk_rec.stored_size);
            }
        }
    }

    // Build candidate list with per-version solo exclusive bytes estimate
    let mut deletable_candidates: Vec<VersionDeletionCandidate> =
        Vec::with_capacity(deletable_versions.len());
    for v in &deletable_versions {
        let vfiles = files_by_ver.get(&v.id).map(Vec::as_slice).unwrap_or(&[]);
        let mut solo_bytes: u64 = 0;
        let mut counted_hashes: HashSet<&str> = HashSet::new();
        for vf in vfiles {
            if !counted_hashes.insert(vf.blake3_hash.as_str()) {
                continue;
            }
            if exclusive_file_hashes.contains(&vf.blake3_hash)
                && hash_version_freq_in_batch
                    .get(&vf.blake3_hash)
                    .copied()
                    .unwrap_or(0)
                    == 1
            {
                if let Some(&sz) = blob_size_by_hash.get(&vf.blake3_hash) {
                    solo_bytes += sz;
                } else {
                    for cr in db.list_file_chunks(&vf.blake3_hash)? {
                        if let Some(&csz) = exclusive_chunk_sizes.get(&cr.chunk_hash) {
                            solo_bytes += csz;
                        }
                    }
                }
            }
        }
        deletable_candidates.push(VersionDeletionCandidate {
            version_id: v.id.clone(),
            version_label: v.version_label.clone(),
            branch_name: v.branch_name.clone(),
            message: v.message.clone(),
            created_at: v.created_at.clone(),
            file_count: v.file_count,
            raw_size: v.total_raw_size,
            exclusive_bytes: solo_bytes,
        });
    }

    let requested_count = requested_ids.len() as u64;
    if input.dry_run {
        return Ok(DeleteVersionsReport {
            asset_id,
            dry_run: true,
            requested_count,
            deletable: deletable_candidates,
            protected,
            deleted_version_ids: Vec::new(),
            reparented_commits,
            estimated_reclaimable_bytes,
            reclaimable_blobs,
            reclaimable_chunks,
            shared_protected_files,
            shared_protected_chunks,
            removed_blobs: 0,
            removed_chunks: 0,
            reclaimed_bytes: 0,
            remaining_versions: all_asset_versions.len() as u64,
        });
    }

    if !protected.is_empty() && !input.skip_protected {
        let details: Vec<String> = protected
            .iter()
            .map(|p| format!("{} ({}): {}", p.version_label, p.version_id, p.reasons.join("、")))
            .collect();
        return Err(VaultError::ProtectedVersion { details });
    }

    if deletable_versions.is_empty() {
        return Ok(DeleteVersionsReport {
            asset_id,
            dry_run: false,
            requested_count,
            deletable: Vec::new(),
            protected,
            deleted_version_ids: Vec::new(),
            reparented_commits: Vec::new(),
            estimated_reclaimable_bytes: 0,
            reclaimable_blobs: 0,
            reclaimable_chunks: 0,
            shared_protected_files,
            shared_protected_chunks,
            removed_blobs: 0,
            removed_chunks: 0,
            reclaimed_bytes: 0,
            remaining_versions: all_asset_versions.len() as u64,
        });
    }

    // Atomic SQLite transaction: re-verify protection, splice surviving child parents, delete versions!
    let conn = db.connection();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let tx_res: VaultResult<Vec<String>> = (|| {
        let fresh_variant = db.get_variant(&variant_id)?;
        for v in &deletable_versions {
            let fresh_v = db.get_version(&v.id)?;
            let reasons = db.list_commit_protection_reasons(&asset_id, &fresh_variant, &fresh_v)?;
            if !reasons.is_empty() {
                return Err(VaultError::ProtectedVersion {
                    details: vec![format!(
                        "{} ({}): {}",
                        fresh_v.version_label,
                        fresh_v.id,
                        reasons.join("、")
                    )],
                });
            }
        }

        for rp in &reparented_commits {
            db.replace_commit_parents(&rp.commit_id, &rp.new_parents)?;
        }

        let mut deleted_ids = Vec::with_capacity(deletable_versions.len());
        for v in &deletable_versions {
            conn.execute(
                "DELETE FROM versions WHERE id = ?1",
                rusqlite::params![v.id],
            )?;
            deleted_ids.push(v.id.clone());
        }

        let _ = db.recompute_blob_ref_counts()?;
        let _ = db.touch_asset_updated_at(&asset_id);
        Ok(deleted_ids)
    })();

    let deleted_version_ids = match tx_res {
        Ok(ids) => {
            conn.execute_batch("COMMIT")?;
            ids
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
    };

    let reclaim = if input.run_gc {
        sweep_unreferenced_storage_with_options(
            db,
            cas,
            pinned_hashes,
            Some(&candidate_file_hashes),
            ORPHAN_DISK_GRACE,
        )?
    } else {
        ReclaimSummary::default()
    };

    let remaining_versions = db.list_versions(&variant_id)?.len() as u64;

    Ok(DeleteVersionsReport {
        asset_id,
        dry_run: false,
        requested_count,
        deletable: deletable_candidates,
        protected,
        deleted_version_ids,
        reparented_commits,
        estimated_reclaimable_bytes,
        reclaimable_blobs,
        reclaimable_chunks,
        shared_protected_files,
        shared_protected_chunks,
        removed_blobs: reclaim.removed_blobs,
        removed_chunks: reclaim.removed_chunks,
        reclaimed_bytes: reclaim.reclaimed_bytes,
        remaining_versions,
    })
}

/// Computes nearest surviving ancestors for a surviving commit when one or more of its parents
/// are in `deleted_set`, preserving ordinal order and avoiding duplicates or cycles.
fn resolve_surviving_ancestors(
    commit_id: &str,
    old_parents: &[String],
    deleted_set: &HashSet<String>,
    parents_map: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen_out: HashSet<String> = HashSet::new();

    for p in old_parents {
        if !deleted_set.contains(p) {
            if p != commit_id && seen_out.insert(p.clone()) {
                out.push(p.clone());
            }
            continue;
        }
        let mut queue: VecDeque<String> = VecDeque::new();
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(p.clone());
        queue.push_back(p.clone());
        while let Some(curr) = queue.pop_front() {
            if let Some(gps) = parents_map.get(&curr) {
                for gp in gps {
                    if !deleted_set.contains(gp) {
                        if gp != commit_id && seen_out.insert(gp.clone()) {
                            out.push(gp.clone());
                        }
                    } else if visited.insert(gp.clone()) {
                        queue.push_back(gp.clone());
                    }
                }
            }
        }
    }
    out
}

/// Full M3G Root-Tracing Garbage Collection (supports `dry_run = true` preview!).
/// Traces ALL live roots per §9 #6:
/// 1. Explicit `refs` (branches + tags)
/// 2. Release versions (`is_release = 1`) and `safety-backup` versions
/// 3. Active workspace working copy baselines (`working_copies.base_commit_id`)
/// 4. Unconfirmed `outbox` commits (`status != 'confirmed'`)
/// 5. Local `shelves` base commits AND shelved file hashes directly!
/// 6. Active job leases + locked outfit/assembly/media referenced target commits!
/// Traverses full `commit_parents` + legacy `parent_version_id` ancestry DAG.
/// Also detects and cleans untracked stale disk orphans in `objects/`/`chunks/`, expired `exports/dl-*`,
/// and orphan `cache/thumbnails/` files without risking active concurrent writes.
/// Deleting character A's branch NEVER reclaims any file or chunk still referenced by character B or any live root!
pub fn root_tracing_gc(db: &VaultDb, cas: &CasStore, dry_run: bool) -> VaultResult<GcV2Report> {
    root_tracing_gc_with_options(db, cas, dry_run, &HashSet::new(), ORPHAN_DISK_GRACE)
}

pub fn root_tracing_gc_with_options(
    db: &VaultDb,
    cas: &CasStore,
    dry_run: bool,
    pinned_hashes: &HashSet<String>,
    grace: Duration,
) -> VaultResult<GcV2Report> {
    let mut root_commits: HashSet<String> = HashSet::new();
    let mut direct_file_roots: HashSet<String> = HashSet::new();
    let mut pinned_lower: HashSet<String> = HashSet::with_capacity(pinned_hashes.len());
    for h in pinned_hashes {
        let lower = h.to_ascii_lowercase();
        direct_file_roots.insert(lower.clone());
        pinned_lower.insert(lower);
    }
    let mut retained_reasons = Vec::new();
    if !pinned_lower.is_empty() {
        retained_reasons.push(format!("并发上传保护对象: {} 项", pinned_lower.len()));
    }

    // Root 1: All explicit refs (branches + tags)
    let all_refs = db.list_all_refs_raw()?;
    for r in &all_refs {
        root_commits.insert(r.target_version_id.clone());
    }
    retained_reasons.push(format!("显式分支/标签引用: {} 条", all_refs.len()));

    // Root 1b: All variants' current active_version_id (protects detached/unbranched active versions!)
    let all_variants = db.list_variants()?;
    let mut active_var_roots = 0usize;
    for var in &all_variants {
        if let Some(ref avid) = var.active_version_id {
            if !avid.trim().is_empty() {
                root_commits.insert(avid.clone());
                active_var_roots += 1;
            }
        }
    }
    if active_var_roots > 0 {
        retained_reasons.push(format!("资产当前活跃版本: {} 个", active_var_roots));
    }

    // Root 2: Release versions & safety backups
    let all_versions = db.list_all_versions_raw()?;
    let mut release_or_backup_count = 0usize;
    for v in &all_versions {
        if v.is_release || v.branch_name == SAFETY_BACKUP_BRANCH {
            root_commits.insert(v.id.clone());
            release_or_backup_count += 1;
        }
    }
    retained_reasons.push(format!("正式版与安全备份保护: {} 个提交", release_or_backup_count));

    // Root 3: Working copy baselines
    let copies = db.list_working_copies(None)?;
    let mut copy_roots = 0usize;
    for wc in &copies {
        if let Some(ref base) = wc.base_commit_id {
            root_commits.insert(base.clone());
            copy_roots += 1;
        }
    }
    if copy_roots > 0 {
        retained_reasons.push(format!("个人工作区基线引用: {} 个副本", copy_roots));
    }

    // Root 4: Unconfirmed outbox commits
    let outbox_entries = db.list_outbox(None)?;
    let mut outbox_roots = 0usize;
    for ob in &outbox_entries {
        if ob.status != "confirmed" {
            root_commits.insert(ob.commit_id.clone());
            outbox_roots += 1;
        }
    }
    if outbox_roots > 0 {
        retained_reasons.push(format!("离线待推队列保护: {} 条待推提交", outbox_roots));
    }

    // Root 5: Shelves (both base commits AND shelved modified files in CAS!)
    let shelves = db.list_shelves(None)?;
    let mut shelf_file_roots = 0usize;
    for sh in &shelves {
        if let Some(ref base) = sh.base_commit_id {
            root_commits.insert(base.clone());
        }
        for f in &sh.files {
            if !f.blake3_hash.is_empty() {
                direct_file_roots.insert(f.blake3_hash.clone());
                shelf_file_roots += 1;
            }
        }
    }
    if !shelves.is_empty() {
        retained_reasons.push(format!(
            "本地暂存保护: {} 个暂存 ({} 个文件对象)",
            shelves.len(),
            shelf_file_roots
        ));
    }

    // Root 6 (Wave 3): Active job leases + locked outfit/assembly/media referenced target commits!
    let leases = db.list_active_leases()?;
    let mut lease_count = 0usize;
    for l in &leases {
        if let Some(ref cid) = l.commit_id {
            root_commits.insert(cid.clone());
            lease_count += 1;
        }
        if let Some(ref fh) = l.file_hash {
            direct_file_roots.insert(fh.clone());
            lease_count += 1;
        }
    }
    if lease_count > 0 {
        retained_reasons.push(format!("活动任务租约保护: {} 项", lease_count));
    }
    let ref_targets = db.list_all_referenced_target_commits()?;
    if !ref_targets.is_empty() {
        retained_reasons.push(format!(
            "搭配/依赖/演出轨道锁定版本保护: {} 个提交",
            ref_targets.len()
        ));
        for cid in ref_targets {
            root_commits.insert(cid);
        }
    }

    // Root 7: Skill & Lesson Hub revision attachment blobs
    let skill_blob_roots = db.list_all_skill_protected_blob_hashes()?;
    if !skill_blob_roots.is_empty() {
        retained_reasons.push(format!("技能库附件保护: {} 项", skill_blob_roots.len()));
        direct_file_roots.extend(skill_blob_roots);
    }

    // Root 7b: Tool & Plugin Bundle revision files
    let tool_blob_roots = db.list_tool_bundle_referenced_hashes()?;
    if !tool_blob_roots.is_empty() {
        retained_reasons.push(format!("工具与插件包保护: {} 项", tool_blob_roots.len()));
        direct_file_roots.extend(tool_blob_roots);
    }

    // Root 7c: Production Project revision files (active non-deleted projects)
    let project_blob_roots = db.list_project_referenced_hashes()?;
    if !project_blob_roots.is_empty() {
        retained_reasons.push(format!("工程文件保护: {} 项", project_blob_roots.len()));
        direct_file_roots.extend(project_blob_roots);
    }

    // Root 8: Pending placeholder / uploading commits + any existing blobs/chunks referenced in pending_commit_files
    let (pending_commit_ids, pending_blob_roots, pending_chunk_roots) =
        db.list_pending_commit_protected_hashes()?;
    let pending_protected_count =
        pending_commit_ids.len() + pending_blob_roots.len() + pending_chunk_roots.len();
    if pending_protected_count > 0 {
        retained_reasons.push(format!(
            "待同步占位提交保护: {} 项",
            pending_commit_ids.len()
        ));
        for cid in pending_commit_ids {
            root_commits.insert(cid);
        }
        direct_file_roots.extend(pending_blob_roots);
    }

    // BFS over commit_parents + legacy parent_version_id to collect ALL reachable commits
    let mut reachable_commits: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = root_commits.iter().cloned().collect();
    while let Some(cid) = queue.pop_front() {
        if !reachable_commits.insert(cid.clone()) {
            continue;
        }
        for p in db.list_commit_parents(&cid)? {
            if !reachable_commits.contains(&p) {
                queue.push_back(p);
            }
        }
    }

    // Collect all reachable file hashes from reachable commits + direct shelf/lease roots
    let mut reachable_files: HashSet<String> = direct_file_roots;
    for cid in &reachable_commits {
        for vf in db.list_version_files(cid)? {
            reachable_files.insert(vf.blake3_hash);
        }
    }

    let all_layouts = db.list_all_file_layouts()?;
    for l in &all_layouts {
        if reachable_files.contains(&l.file_hash) {
            if let Some(ref legacy) = l.legacy_blob_hash {
                if !legacy.is_empty() {
                    reachable_files.insert(legacy.clone());
                }
            }
        }
    }

    // Collect all reachable chunk hashes from reachable chunked files + pending commits + pinned in-flight uploads
    let mut reachable_chunks: HashSet<String> = pinned_lower.clone();
    reachable_chunks.extend(pending_chunk_roots);
    for fh in &reachable_files {
        for cr in db.list_file_chunks(fh)? {
            reachable_chunks.insert(cr.chunk_hash);
        }
    }

    let unreachable_versions: Vec<&crate::models::Version> = all_versions
        .iter()
        .filter(|v| !reachable_commits.contains(&v.id))
        .collect();
    let candidate_versions = unreachable_versions.len() as u64;

    // Track file/chunk hashes explicitly owned by unreachable versions being purged in this GC run
    // (as opposed to fresh `ref_count = 0` blobs/chunks from an in-flight upload that must respect `grace`).
    let mut released_by_unreachable_files: HashSet<String> = HashSet::new();
    let mut released_by_unreachable_chunks: HashSet<String> = HashSet::new();
    for v in &unreachable_versions {
        for vf in db.list_version_files(&v.id)? {
            if released_by_unreachable_files.insert(vf.blake3_hash.clone()) {
                for cr in db.list_file_chunks(&vf.blake3_hash)? {
                    released_by_unreachable_chunks.insert(cr.chunk_hash);
                }
            }
        }
    }

    // Protect live Blender 3D preview GLB sidecars whose source `.blend` is reachable;
    // collect dead sidecar rows to clean up when `!dry_run` (outside grace or owned by purged versions).
    let now_sys = SystemTime::now();
    let mut protected_preview_glb_count = 0usize;
    let mut dead_preview_glb_sources: Vec<String> = Vec::new();
    let preview_glbs = db.list_all_blob_preview_glbs()?;
    for preview in &preview_glbs {
        if reachable_files.contains(&preview.source_blake3_hash) {
            if !preview.glb_blake3_hash.is_empty() {
                reachable_files.insert(preview.glb_blake3_hash.clone());
            }
            protected_preview_glb_count += 1;
        }
    }
    for preview in &preview_glbs {
        if reachable_files.contains(&preview.source_blake3_hash) {
            continue;
        }
        let from_unreachable_ver = released_by_unreachable_files.contains(&preview.source_blake3_hash);
        let within_grace = !from_unreachable_ver
            && (is_rfc3339_within_grace(&preview.created_at, grace)
                || is_blob_file_within_grace(cas, &preview.glb_blake3_hash, now_sys, grace));
        if within_grace {
            continue;
        }
        dead_preview_glb_sources.push(preview.source_blake3_hash.clone());
        if from_unreachable_ver
            && !preview.glb_blake3_hash.is_empty()
            && !reachable_files.contains(&preview.glb_blake3_hash)
        {
            released_by_unreachable_files.insert(preview.glb_blake3_hash.clone());
        }
    }
    if protected_preview_glb_count > 0 {
        retained_reasons.push(format!(
            "Blender 3D 预览 GLB 侧车保护: {} 项",
            protected_preview_glb_count
        ));
    }

    // Identify unreachable whole blobs & chunked file layouts + unreachable physical chunks
    let all_blobs = db.list_blobs()?;
    let db_blob_hashes: HashSet<String> = all_blobs.iter().map(|b| b.blake3_hash.clone()).collect();
    let layout_map: HashMap<String, LayoutKind> = all_layouts
        .into_iter()
        .map(|l| (l.file_hash, l.layout_kind))
        .collect();

    let mut unreachable_blobs = Vec::new();
    let mut reclaimable_bytes: u64 = 0;
    let mut grace_protected_inflight: u64 = 0;

    for b in all_blobs {
        if !reachable_files.contains(&b.blake3_hash) {
            let from_unreachable_ver = released_by_unreachable_files.contains(&b.blake3_hash);
            if !from_unreachable_ver
                && (is_rfc3339_within_grace(&b.created_at, grace)
                    || is_blob_file_within_grace(cas, &b.blake3_hash, now_sys, grace))
            {
                grace_protected_inflight += 1;
                continue;
            }
            let kind = layout_map
                .get(&b.blake3_hash)
                .copied()
                .unwrap_or(LayoutKind::WholeBlob);
            if kind == LayoutKind::WholeBlob {
                reclaimable_bytes += b.stored_size;
            }
            unreachable_blobs.push((b, kind));
        }
    }

    let all_chunks = db.list_chunks()?;
    let db_chunk_hashes: HashSet<String> =
        all_chunks.iter().map(|c| c.chunk_hash.clone()).collect();
    let mut unreachable_chunks = Vec::new();
    for c in all_chunks {
        if !reachable_chunks.contains(&c.chunk_hash) {
            let from_unreachable_ver = released_by_unreachable_chunks.contains(&c.chunk_hash);
            if !from_unreachable_ver
                && (is_rfc3339_within_grace(&c.created_at, grace)
                    || is_chunk_file_within_grace(cas, &c.chunk_hash, now_sys, grace))
            {
                grace_protected_inflight += 1;
                continue;
            }
            reclaimable_bytes += c.stored_size;
            unreachable_chunks.push(c);
        }
    }
    if grace_protected_inflight > 0 {
        retained_reasons.push(format!(
            "宽限期内未提交上传对象保护(10分钟): {} 项",
            grace_protected_inflight
        ));
    }

    // Scan disk for stale untracked orphans (respecting grace window against concurrent staging),
    // expired temporary downloads, and orphan variant thumbnails.
    let orphan_obj_files = scan_stale_orphan_cas_files(
        &cas.objects_dir(),
        &reachable_files,
        &db_blob_hashes,
        now_sys,
        grace,
    );
    let orphan_chunk_files = scan_stale_orphan_cas_files(
        &cas.chunks_dir(),
        &reachable_chunks,
        &db_chunk_hashes,
        now_sys,
        grace,
    );
    let orphan_disk_files = (orphan_obj_files.len() + orphan_chunk_files.len()) as u64;
    let orphan_disk_bytes: u64 = orphan_obj_files
        .iter()
        .chain(orphan_chunk_files.iter())
        .map(|(_, sz)| *sz)
        .sum();

    let expired_exports = scan_expired_export_files(&cas.exports_dir(), now_sys, EXPIRED_EXPORT_TTL);
    let expired_export_files = expired_exports.len() as u64;
    let expired_export_bytes: u64 = expired_exports.iter().map(|(_, sz)| *sz).sum();

    let orphan_thumbs = scan_orphan_thumbnail_files(db, cas, now_sys, grace)?;
    let orphan_thumbnail_files = orphan_thumbs.len() as u64;
    let orphan_thumbnail_bytes: u64 = orphan_thumbs.iter().map(|(_, sz)| *sz).sum();

    reclaimable_bytes += orphan_disk_bytes + expired_export_bytes + orphan_thumbnail_bytes;

    let candidate_blobs = unreachable_blobs.len() as u64;
    let candidate_chunks = unreachable_chunks.len() as u64;
    let mut removed_versions: u64 = 0;
    let mut removed_blobs: u64 = 0;
    let mut removed_chunks: u64 = 0;
    let mut reclaimed_bytes: u64 = 0;

    if !dry_run {
        // Delete dead Blender 3D preview GLB sidecar rows before blob sweep so unreferenced GLBs
        // are cleanly reclaimed in the same run.
        let mut removed_preview_rows = 0u64;
        for src_hash in &dead_preview_glb_sources {
            if db.delete_blob_preview_glb(src_hash).unwrap_or(false) {
                removed_preview_rows += 1;
            }
        }

        // Delete unreachable versions first so version_files FK releases unreachable blobs safely!
        for v in &unreachable_versions {
            if db.delete_version(&v.id).is_ok() {
                removed_versions += 1;
            }
        }

        for (b, kind) in unreachable_blobs {
            // Double check no version_files still references this hash
            let still_used: i64 = db.connection().query_row(
                "SELECT COUNT(*) FROM version_files WHERE blake3_hash = ?1",
                rusqlite::params![b.blake3_hash],
                |row| row.get(0),
            )?;
            if still_used > 0 {
                continue;
            }
            if kind == LayoutKind::WholeBlob {
                let freed = cas.remove_blob_files(&b.blake3_hash)?;
                reclaimed_bytes += if freed > 0 { freed } else { b.stored_size };
            }
            db.delete_file_layout_and_chunks(&b.blake3_hash)?;
            let _ = db.delete_analysis_and_compat_for_hash(&b.blake3_hash);
            removed_blobs += 1;
        }

        for c in unreachable_chunks {
            let still_used: i64 = db.connection().query_row(
                "SELECT COUNT(*) FROM file_chunks WHERE chunk_hash = ?1",
                rusqlite::params![c.chunk_hash],
                |row| row.get(0),
            )?;
            if still_used > 0 {
                continue;
            }
            let freed = cas.remove_chunk_file(&c.chunk_hash)?;
            db.delete_chunk_record(&c.chunk_hash)?;
            removed_chunks += 1;
            reclaimed_bytes += if freed > 0 { freed } else { c.stored_size };
        }

        for (path, sz) in orphan_obj_files.into_iter().chain(orphan_chunk_files) {
            if fs::remove_file(&path).is_ok() {
                reclaimed_bytes += sz;
                if let Some(parent) = path.parent() {
                    let _ = fs::remove_dir(parent);
                    if let Some(gp) = parent.parent() {
                        if gp != cas.objects_dir() && gp != cas.chunks_dir() {
                            let _ = fs::remove_dir(gp);
                        }
                    }
                }
            }
        }

        for (path, sz) in expired_exports {
            if fs::remove_file(&path).is_ok() {
                reclaimed_bytes += sz;
            }
        }

        for (path, sz) in orphan_thumbs {
            if fs::remove_file(&path).is_ok() {
                reclaimed_bytes += sz;
            }
        }

        let _ = db.recompute_blob_ref_counts();
        let _ = db.recompute_chunk_ref_counts();
        if removed_versions > 0
            || removed_blobs > 0
            || removed_chunks > 0
            || removed_preview_rows > 0
            || orphan_disk_files > 0
            || expired_export_files > 0
            || orphan_thumbnail_files > 0
        {
            db.checkpoint_wal_truncate();
        }
    }

    Ok(GcV2Report {
        dry_run,
        root_commits: root_commits.len() as u64,
        reachable_commits: reachable_commits.len() as u64,
        reachable_files: reachable_files.len() as u64,
        reachable_chunks: reachable_chunks.len() as u64,
        candidate_versions,
        removed_versions,
        candidate_blobs,
        candidate_chunks,
        removed_blobs,
        removed_chunks,
        orphan_disk_files,
        orphan_disk_bytes,
        expired_export_files,
        expired_export_bytes,
        orphan_thumbnail_files,
        orphan_thumbnail_bytes,
        reclaimable_bytes,
        reclaimed_bytes,
        retained_reasons,
    })
}

fn is_older_than(meta: &fs::Metadata, now: SystemTime, threshold: Duration) -> bool {
    meta.modified()
        .ok()
        .and_then(|mtime| now.duration_since(mtime).ok())
        .map(|age| age >= threshold)
        .unwrap_or(false)
}

fn scan_stale_orphan_cas_files(
    dir: &Path,
    reachable: &HashSet<String>,
    tracked_in_db: &HashSet<String>,
    now: SystemTime,
    grace: Duration,
) -> Vec<(std::path::PathBuf, u64)> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !is_older_than(&meta, now, grace) {
            continue;
        }
        if fname.starts_with(".tmp-") {
            out.push((path.to_path_buf(), meta.len()));
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if (ext == "zst" || ext == "raw")
            && stem.len() == 64
            && stem.bytes().all(|b| b.is_ascii_hexdigit())
        {
            let lower = stem.to_ascii_lowercase();
            // Only collect disk-only orphans (tracked DB orphans are already handled in unreachable_blobs/chunks)
            if !reachable.contains(&lower) && !tracked_in_db.contains(&lower) {
                out.push((path.to_path_buf(), meta.len()));
            }
        }
    }
    out
}

fn scan_expired_export_files(
    exports_dir: &Path,
    now: SystemTime,
    ttl: Duration,
) -> Vec<(std::path::PathBuf, u64)> {
    if !exports_dir.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(exports_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let is_temp_dl = fname.starts_with("dl-") || fname.starts_with(".tmp-dl-");
            if is_temp_dl && is_older_than(&meta, now, ttl) {
                out.push((path, meta.len()));
            }
        }
    }
    out
}

fn sanitize_thumb_stem(variant_id: &str) -> String {
    variant_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn scan_orphan_thumbnail_files(
    db: &VaultDb,
    cas: &CasStore,
    now: SystemTime,
    grace: Duration,
) -> VaultResult<Vec<(std::path::PathBuf, u64)>> {
    let thumbs_dir = cas.thumbnails_dir();
    if !thumbs_dir.is_dir() {
        return Ok(Vec::new());
    }
    let variants = db.list_variants()?;
    let mut valid_stems: HashSet<String> = HashSet::with_capacity(variants.len() * 2);
    let mut referenced_paths = db.list_all_referenced_thumbnail_paths()?;
    for v in &variants {
        let safe = sanitize_thumb_stem(&v.id);
        valid_stems.insert(safe.clone());
        valid_stems.insert(format!("{safe}_2"));
        if let Some(ref p) = v.thumbnail_path {
            referenced_paths.insert(std::path::PathBuf::from(p));
        }
        if let Some(ref p) = v.secondary_thumbnail_path {
            referenced_paths.insert(std::path::PathBuf::from(p));
        }
    }

    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(&thumbs_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if !is_older_than(&meta, now, grace) {
                continue;
            }
            if referenced_paths.contains(&path) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !valid_stems.contains(stem) {
                out.push((path, meta.len()));
            }
        }
    }
    Ok(out)
}

fn file_size_if_exists(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn dir_size_recursive(dir: &Path) -> u64 {
    if !dir.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                total += meta.len();
            }
        }
    }
    total
}
