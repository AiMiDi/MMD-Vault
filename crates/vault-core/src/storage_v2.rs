use crate::archive_reader::{
    is_archived_file_available, ArchivedFileHandle, ResolvedChunkSlice,
};
use crate::cas::{CasStore, StoredBlobInfo};
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{
    CompressionKind, GcV2Report, LayoutKind, StorageEstimateRequest, StorageEstimateResponse,
    StorageStatsResponse,
};
use crate::versioning::SAFETY_BACKUP_BRANCH;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use uuid::Uuid;
use vault_chunks::{chunk_file, ChunkCodec, ChunkStrategy, ChunkingConfig};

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

    let chunked = chunk_file(source_path, config)
        .map_err(|e| VaultError::InvalidArgument(format!("Chunking failed: {e}")))?;

    match chunked.strategy {
        ChunkStrategy::WholeFileRaw | ChunkStrategy::WholeFileZstd => {
            let stored = cas.put_file(source_path)?;
            Ok(StagedM3File::WholeBlob(stored))
        }
        ChunkStrategy::ZstdFrameSplitter
        | ChunkStrategy::FastCdcZstd
        | ChunkStrategy::VmdFormatAware => {
            let mut chunk_meta_map: HashMap<String, (u64, u64, CompressionKind, std::path::PathBuf)> =
                HashMap::with_capacity(chunked.unique_chunks.len());
            let mut unique_chunks = Vec::with_capacity(chunked.unique_chunks.len());

            for ec in &chunked.unique_chunks {
                let codec = match ec.codec {
                    ChunkCodec::Zstd => CompressionKind::Zstd,
                    ChunkCodec::None => CompressionKind::None,
                };
                if let Some((existing_path, existing_codec, existing_stored)) =
                    cas.locate_existing_chunk(&ec.chunk_hash)?
                {
                    unique_chunks.push((
                        ec.chunk_hash.clone(),
                        ec.raw_size,
                        existing_stored,
                        existing_codec,
                    ));
                    chunk_meta_map.insert(
                        ec.chunk_hash.clone(),
                        (ec.raw_size, existing_stored, existing_codec, existing_path),
                    );
                } else {
                    let shard_dir = cas.chunk_shard_dir(&ec.chunk_hash)?;
                    fs::create_dir_all(&shard_dir)?;
                    let tmp = shard_dir.join(format!(
                        ".tmp-chunk-{}-{}.{}",
                        ec.chunk_hash,
                        Uuid::new_v4(),
                        codec.file_ext()
                    ));
                    {
                        let mut f = File::create(&tmp)?;
                        f.write_all(&ec.payload)?;
                        f.sync_all()?;
                    }
                    let final_path = cas.chunk_path(&ec.chunk_hash, codec)?;
                    if !final_path.exists() {
                        if let Err(err) = fs::rename(&tmp, &final_path) {
                            let _ = fs::remove_file(&tmp);
                            if !final_path.exists() {
                                return Err(VaultError::Io(err));
                            }
                        }
                    } else {
                        let _ = fs::remove_file(&tmp);
                    }
                    unique_chunks.push((
                        ec.chunk_hash.clone(),
                        ec.raw_size,
                        ec.stored_size,
                        codec,
                    ));
                    chunk_meta_map.insert(
                        ec.chunk_hash.clone(),
                        (ec.raw_size, ec.stored_size, codec, final_path),
                    );
                }
            }

            let mut layout_chunks = Vec::with_capacity(chunked.refs.len());
            let mut resolved_slices = Vec::with_capacity(chunked.refs.len());
            for r in &chunked.refs {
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

            // Verify byte-exact reconstruction BLAKE3 completely lock-free!
            let handle = ArchivedFileHandle::from_resolved_chunks(
                chunked.file_hash.clone(),
                chunked.raw_size,
                resolved_slices,
            );
            let mut sink = std::io::sink();
            let (reconstructed_len, reconstructed_hash) = handle.stream_to_writer(&mut sink)?;
            if reconstructed_len != chunked.raw_size || reconstructed_hash != chunked.file_hash {
                return Err(VaultError::IntegrityMismatch {
                    hash: chunked.file_hash,
                    actual: reconstructed_hash,
                });
            }

            Ok(StagedM3File::Chunked {
                file_hash: chunked.file_hash,
                raw_size: chunked.raw_size,
                algorithm_id: chunked.algorithm_id,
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

/// Full M3G Root-Tracing Garbage Collection (supports `dry_run = true` preview!).
/// Traces ALL live roots per §9 #6:
/// 1. Explicit `refs` (branches + tags)
/// 2. Release versions (`is_release = 1`) and `safety-backup` versions
/// 3. Active workspace working copy baselines (`working_copies.base_commit_id`)
/// 4. Unconfirmed `outbox` commits (`status != 'confirmed'`)
/// 5. Local `shelves` base commits AND shelved file hashes directly!
/// Traverses full `commit_parents` + legacy `parent_version_id` ancestry DAG.
/// Deleting character A's branch NEVER reclaims any file or chunk still referenced by character B or any live root!
pub fn root_tracing_gc(db: &VaultDb, cas: &CasStore, dry_run: bool) -> VaultResult<GcV2Report> {
    let mut root_commits: HashSet<String> = HashSet::new();
    let mut direct_file_roots: HashSet<String> = HashSet::new();
    let mut retained_reasons = Vec::new();

    // Root 1: All explicit refs (branches + tags)
    let all_refs = db.list_all_refs_raw()?;
    for r in &all_refs {
        root_commits.insert(r.target_version_id.clone());
    }
    retained_reasons.push(format!("显式分支/标签引用: {} 条", all_refs.len()));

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

    // Collect all reachable file hashes from reachable commits + direct shelf roots
    let mut reachable_files: HashSet<String> = direct_file_roots;
    for cid in &reachable_commits {
        for vf in db.list_version_files(cid)? {
            reachable_files.insert(vf.blake3_hash);
        }
    }

    // Collect all reachable chunk hashes from reachable chunked files
    let mut reachable_chunks: HashSet<String> = HashSet::new();
    for fh in &reachable_files {
        for cr in db.list_file_chunks(fh)? {
            reachable_chunks.insert(cr.chunk_hash);
        }
    }

    // Identify unreachable whole blobs & chunked file layouts + unreachable physical chunks
    let all_blobs = db.list_blobs()?;
    let all_layouts = db.list_all_file_layouts()?;
    let layout_map: std::collections::HashMap<String, LayoutKind> = all_layouts
        .into_iter()
        .map(|l| (l.file_hash, l.layout_kind))
        .collect();

    let mut unreachable_blobs = Vec::new();
    let mut reclaimable_bytes: u64 = 0;

    for b in all_blobs {
        if !reachable_files.contains(&b.blake3_hash) {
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
    let mut unreachable_chunks = Vec::new();
    for c in all_chunks {
        if !reachable_chunks.contains(&c.chunk_hash) {
            reclaimable_bytes += c.stored_size;
            unreachable_chunks.push(c);
        }
    }

    let candidate_blobs = unreachable_blobs.len() as u64;
    let candidate_chunks = unreachable_chunks.len() as u64;
    let mut removed_blobs: u64 = 0;
    let mut removed_chunks: u64 = 0;
    let mut reclaimed_bytes: u64 = 0;

    if !dry_run {
        // Delete unreachable versions first so version_files FK releases unreachable blobs safely!
        for v in &all_versions {
            if !reachable_commits.contains(&v.id) {
                let _ = db.delete_version(&v.id);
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
                let _ = cas.delete_blob_file(&b.blake3_hash, b.compression)?;
                reclaimed_bytes += b.stored_size;
            }
            db.delete_file_layout_and_chunks(&b.blake3_hash)?;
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
            reclaimed_bytes += freed.max(c.stored_size);
        }
    }

    Ok(GcV2Report {
        dry_run,
        root_commits: root_commits.len() as u64,
        reachable_commits: reachable_commits.len() as u64,
        reachable_files: reachable_files.len() as u64,
        reachable_chunks: reachable_chunks.len() as u64,
        candidate_blobs,
        candidate_chunks,
        removed_blobs,
        removed_chunks,
        reclaimable_bytes,
        reclaimed_bytes,
        retained_reasons,
    })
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
