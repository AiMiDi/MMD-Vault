use crate::archive_reader::{ArchivedFileHandle, ResolvedChunkSlice};
use crate::cas::{CasStore, StoredBlobInfo};
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{
    CompressionKind, CorruptedBlob, CreateVersionInput, FileRole, FileRoleCounts, GcReport,
    LayoutKind, ManifestDiff, ModifiedFileDiff, RestoreOptions, RestoreReport, SnapshotFileInput,
    SourceType, VaultVerifyReport, Version, VersionFile,
};
use chrono::Utc;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;
use walkdir::WalkDir;

pub const DEFAULT_BRANCH: &str = "main";
pub const SAFETY_BACKUP_BRANCH: &str = "safety-backup";

/// Normalizes a relative path to use POSIX `/` separators and validates against path traversal.
pub fn normalize_rel_path(rel: &str) -> VaultResult<String> {
    let replaced = rel.replace('\\', "/");
    let path = Path::new(&replaced);
    let mut parts: Vec<String> = Vec::new();

    for comp in path.components() {
        match comp {
            Component::Normal(os) => {
                let s = os.to_string_lossy().to_string();
                if !s.is_empty() {
                    parts.push(s);
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(VaultError::PathViolation(format!(
                    "Unsafe relative path not allowed: {rel}"
                )));
            }
        }
    }

    if parts.is_empty() {
        return Err(VaultError::InvalidArgument(format!(
            "Empty relative path: {rel}"
        )));
    }

    Ok(parts.join("/"))
}

/// Suggests the next sequential version label for a given variant and branch.
pub fn suggest_next_label(db: &VaultDb, variant_id: &str, branch_name: &str) -> VaultResult<String> {
    let versions = db.list_versions_on_branch(variant_id, branch_name)?;
    if branch_name == SAFETY_BACKUP_BRANCH {
        let max_num = versions
            .iter()
            .filter_map(|v| {
                v.version_label
                    .strip_prefix("backup-")
                    .and_then(|n| n.parse::<u64>().ok())
            })
            .max()
            .unwrap_or(0);
        return Ok(format!("backup-{}", max_num + 1));
    }

    if versions.is_empty() {
        return Ok("v1.0".to_string());
    }

    // Parse latest semantic-like `v<major>.<minor>` across branch versions to guarantee monotonic increment.
    let mut best: Option<(u64, u64)> = None;
    for v in &versions {
        if let Some((maj, min)) = parse_v_major_minor(&v.version_label) {
            best = match best {
                Some(curr) if curr >= (maj, min) => Some(curr),
                _ => Some((maj, min)),
            };
        }
    }

    if let Some((maj, min)) = best {
        Ok(format!("v{}.{}", maj, min + 1))
    } else {
        Ok(format!("v1.{}", versions.len()))
    }
}

fn parse_v_major_minor(label: &str) -> Option<(u64, u64)> {
    let trimmed = label.trim().trim_start_matches(['v', 'V']);
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor))
}

/// Walks a directory and collects candidate tracked files (skipping VCS, SavePoints metadata, and temp files).
pub fn collect_directory_files(dir: &Path) -> VaultResult<Vec<SnapshotFileInput>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut results = Vec::new();
    for entry in WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !is_ignored_entry(e.path(), dir))
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if file_name.starts_with(".restore-tmp-")
            || file_name.starts_with(".tmp-")
            || file_name.ends_with(".blend1")
            || file_name.ends_with(".blend2")
            || file_name.ends_with(".npz")
            || file_name.ends_with(".npy")
        {
            continue;
        }
        let rel = match path.strip_prefix(dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let rel_str = normalize_rel_path(&rel.to_string_lossy())?;
        let role = FileRole::classify_path(path);
        results.push(SnapshotFileInput {
            rel_path: rel_str,
            abs_source_path: path.to_string_lossy().to_string(),
            role,
        });
    }
    results.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(results)
}

fn is_ignored_entry(path: &Path, root: &Path) -> bool {
    if path == root {
        return false;
    }
    let name = match path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => return false,
    };
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git" | ".svn" | ".hg" | "__pycache__" | "node_modules" | ".vscode" | ".agents"
    ) || lower.ends_with("_history")
        || lower.starts_with(".savepoints")
}

/// Pre-staged snapshot file written to CAS lock-free before acquiring SQLite locks.
#[derive(Debug, Clone)]
pub struct StagedVersionFile {
    pub item: SnapshotFileInput,
    pub stored: StoredBlobInfo,
    pub mtime: i64,
}

/// Deduplicates relative paths and streams every file into CAS (BLAKE3 + Zstd + atomic rename)
/// completely WITHOUT touching SQLite or holding any engine lock.
pub fn stage_version_files(
    cas: &CasStore,
    files: Vec<SnapshotFileInput>,
) -> VaultResult<Vec<StagedVersionFile>> {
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

    let mut staged = Vec::with_capacity(normalized_inputs.len());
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

        let stored = cas.put_file(src_path)?;
        staged.push(StagedVersionFile {
            item,
            stored,
            mtime,
        });
    }
    Ok(staged)
}

/// Commits pre-staged CAS files as a version snapshot inside a fast SQLite transaction (0 CAS disk I/O).
pub fn commit_staged_version(
    db: &VaultDb,
    input: CreateVersionInput,
    staged: Vec<StagedVersionFile>,
    update_variant_active: bool,
) -> VaultResult<(Version, Vec<VersionFile>)> {
    let variant = db.get_variant(&input.variant_id)?;

    let branch_name = input
        .branch_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_BRANCH)
        .to_string();

    let version_label = match input
        .version_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(lbl) => lbl.to_string(),
        None => suggest_next_label(db, &variant.id, &branch_name)?,
    };

    // Determine parent version if omitted: prefer explicit branch ref in `refs`, else latest on same branch, else active version.
    let parent_version_id = match input.parent_version_id {
        Some(pid) => Some(pid),
        None => {
            let explicit_ref_head = if branch_name != SAFETY_BACKUP_BRANCH {
                db.resolve_asset_ids(&variant.id)
                    .ok()
                    .and_then(|(aid, _)| {
                        db.get_ref(&aid, crate::models::RefKind::Branch, &branch_name)
                            .ok()
                            .flatten()
                    })
                    .map(|r| r.target_version_id)
            } else {
                None
            };
            if explicit_ref_head.is_some() {
                explicit_ref_head
            } else {
                let branch_versions = db.list_versions_on_branch(&variant.id, &branch_name)?;
                if let Some(latest) = branch_versions.first() {
                    Some(latest.id.clone())
                } else {
                    variant.active_version_id.clone()
                }
            }
        }
    };

    let version_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();

    let mut prepared_files: Vec<(VersionFile, StoredBlobInfo)> = Vec::with_capacity(staged.len());
    let mut total_raw_size: u64 = 0;
    let mut total_stored_size: u64 = 0;
    let mut role_counts = FileRoleCounts::default();
    let mut seen_hashes_in_tx: HashSet<String> = HashSet::new();

    for sf in staged {
        let already_known = seen_hashes_in_tx.contains(&sf.stored.blake3_hash)
            || db.get_blob(&sf.stored.blake3_hash)?.is_some();
        seen_hashes_in_tx.insert(sf.stored.blake3_hash.clone());

        let incremental_stored = if already_known {
            0
        } else {
            sf.stored.stored_size
        };

        total_raw_size += sf.stored.raw_size;
        total_stored_size += incremental_stored;
        role_counts.increment(sf.item.role);

        let vf = VersionFile {
            id: Uuid::new_v4().to_string(),
            version_id: version_id.clone(),
            rel_path: sf.item.rel_path,
            abs_source_path: sf.item.abs_source_path,
            role: sf.item.role,
            blake3_hash: sf.stored.blake3_hash.clone(),
            raw_size: sf.stored.raw_size,
            stored_size: incremental_stored,
            mtime: sf.mtime,
        };
        prepared_files.push((vf, sf.stored));
    }

    let version = Version {
        id: version_id.clone(),
        variant_id: variant.id.clone(),
        parent_version_id,
        branch_name,
        version_label,
        message: input.message,
        is_release: input.is_release,
        source_type: input.source_type,
        source_ref: input.source_ref,
        thumbnail_path: input.thumbnail_path.clone().or(variant.thumbnail_path.clone()),
        total_raw_size,
        total_stored_size,
        file_count: prepared_files.len() as u64,
        pmx_stats: input.pmx_stats.clone(),
        created_at: now,
    };

    // Persist blobs + version + version_files atomically inside a SQLite transaction.
    let conn = db.connection();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let db_res: VaultResult<Vec<VersionFile>> = (|| {
        db.insert_version(&version)?;
        if let Some(ref pid) = version.parent_version_id {
            db.insert_commit_parents(&version.id, std::slice::from_ref(pid))?;
        }
        let mut files_out = Vec::with_capacity(prepared_files.len());
        for (vf, stored) in prepared_files {
            db.record_blob_ref(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )?;
            db.insert_version_file(&vf)?;
            files_out.push(vf);
        }
        if version.branch_name != SAFETY_BACKUP_BRANCH {
            if let Ok((asset_id, _)) = db.resolve_asset_ids(&variant.id) {
                let _ =
                    db.advance_branch_ref(&asset_id, &version.branch_name, &version.id, "v1_snapshot");
            }
        }
        if update_variant_active {
            db.update_variant_active_version(
                &variant.id,
                Some(&version.id),
                input.pmx_stats.as_ref(),
                input.thumbnail_path.as_deref(),
            )?;
        }
        Ok(files_out)
    })();

    match db_res {
        Ok(files_out) => {
            conn.execute_batch("COMMIT")?;
            Ok((version, files_out))
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

/// Creates a version snapshot by ingesting all provided files into CAS and recording the manifest in SQLite.
pub fn create_version(
    db: &VaultDb,
    cas: &CasStore,
    mut input: CreateVersionInput,
    update_variant_active: bool,
) -> VaultResult<(Version, Vec<VersionFile>)> {
    let _ = db.get_variant(&input.variant_id)?;
    let files = std::mem::take(&mut input.files);
    let staged = stage_version_files(cas, files)?;
    commit_staged_version(db, input, staged, update_variant_active)
}

/// Computes manifest diff between two versions by BLAKE3 hash & relative path.
pub fn diff_versions(
    db: &VaultDb,
    from_version_id: &str,
    to_version_id: &str,
) -> VaultResult<ManifestDiff> {
    // Ensure both versions exist
    let _ = db.get_version(from_version_id)?;
    let _ = db.get_version(to_version_id)?;

    let from_files = db.list_version_files(from_version_id)?;
    let to_files = db.list_version_files(to_version_id)?;

    let from_map: BTreeMap<String, VersionFile> = from_files
        .into_iter()
        .map(|f| (f.rel_path.clone(), f))
        .collect();
    let to_map: BTreeMap<String, VersionFile> = to_files
        .into_iter()
        .map(|f| (f.rel_path.clone(), f))
        .collect();

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut modified = Vec::new();
    let mut unchanged_count: u64 = 0;

    for (rel, to_f) in &to_map {
        match from_map.get(rel) {
            None => added.push(to_f.clone()),
            Some(from_f) => {
                if from_f.blake3_hash == to_f.blake3_hash {
                    unchanged_count += 1;
                } else {
                    modified.push(ModifiedFileDiff {
                        rel_path: rel.clone(),
                        role: to_f.role,
                        before_hash: from_f.blake3_hash.clone(),
                        after_hash: to_f.blake3_hash.clone(),
                        before_size: from_f.raw_size,
                        after_size: to_f.raw_size,
                        size_delta: to_f.raw_size as i64 - from_f.raw_size as i64,
                    });
                }
            }
        }
    }

    for (rel, from_f) in &from_map {
        if !to_map.contains_key(rel) {
            removed.push(from_f.clone());
        }
    }

    Ok(ManifestDiff {
        from_version_id: from_version_id.to_string(),
        to_version_id: to_version_id.to_string(),
        added,
        removed,
        modified,
        unchanged_count,
    })
}

/// Safely restores a version from CAS to either the variant's working directory or a custom target dir.
/// When `create_safety_backup` is true and target dir already contains tracked files, first creates
/// an automatic snapshot on branch `safety-backup` so mistakes are always recoverable.
pub fn restore_version(
    db: &VaultDb,
    cas: &CasStore,
    version_id: &str,
    options: RestoreOptions,
) -> VaultResult<RestoreReport> {
    let version = db.get_version(version_id)?;
    let variant = db.get_variant(&version.variant_id)?;
    let files = db.list_version_files(version_id)?;

    let restoring_to_work_dir = options.target_dir.is_none();
    let target_dir = match options.target_dir {
        Some(ref custom) if !custom.trim().is_empty() => PathBuf::from(custom),
        _ => PathBuf::from(&variant.work_dir),
    };

    // Pre-validate all relative paths & verify blobs exist before mutating target_dir.
    let mut restore_plan: Vec<(VersionFile, PathBuf, Option<crate::models::CompressionKind>)> =
        Vec::with_capacity(files.len());
    for vf in files {
        let safe_rel = normalize_rel_path(&vf.rel_path)?;
        let dest_path = target_dir.join(Path::new(&safe_rel));
        let blob_comp = db.get_blob(&vf.blake3_hash)?.map(|b| b.compression);
        // Verify blob exists on disk before starting restore
        if cas.locate_existing_blob(&vf.blake3_hash)?.is_none() {
            let expected = cas.blob_path(
                &vf.blake3_hash,
                blob_comp.unwrap_or(crate::models::CompressionKind::Zstd),
            )?;
            return Err(VaultError::BlobMissing {
                hash: vf.blake3_hash,
                path: expected,
            });
        }
        restore_plan.push((vf, dest_path, blob_comp));
    }

    // Create safety backup BEFORE touching any files in target_dir.
    let mut safety_backup_version_id: Option<String> = None;
    let mut safety_backup_label: Option<String> = None;
    if options.create_safety_backup && target_dir.exists() {
        let existing_files = collect_directory_files(&target_dir)?;
        if !existing_files.is_empty() {
            let backup_msg = options.backup_message.unwrap_or_else(|| {
                format!("恢复到 {} 前的自动安全备份", version.version_label)
            });
            let (backup_ver, _) = create_version(
                db,
                cas,
                CreateVersionInput {
                    variant_id: variant.id.clone(),
                    parent_version_id: variant.active_version_id.clone(),
                    branch_name: Some(SAFETY_BACKUP_BRANCH.to_string()),
                    version_label: None,
                    message: backup_msg,
                    is_release: false,
                    source_type: SourceType::Snapshot,
                    source_ref: Some(format!("pre-restore:{}", version.id)),
                    thumbnail_path: variant.thumbnail_path.clone(),
                    pmx_stats: variant.pmx_stats.clone(),
                    files: existing_files,
                },
                false,
            )?;
            safety_backup_version_id = Some(backup_ver.id);
            safety_backup_label = Some(backup_ver.version_label);
        }
    }

    fs::create_dir_all(&target_dir)?;

    let mut restored_files: u64 = 0;
    let mut restored_bytes: u64 = 0;

    for (vf, dest_path, _blob_comp) in restore_plan {
        let handle = crate::archive_reader::open_archived_file(db, cas, &vf.blake3_hash)?;
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let parent = dest_path.parent().unwrap_or_else(|| Path::new("."));
        let tmp_dest = parent.join(format!(".restore-tmp-{}", Uuid::new_v4()));
        let written = {
            let file = fs::File::create(&tmp_dest)?;
            let mut writer = std::io::BufWriter::new(file);
            let res = handle.stream_to_writer(&mut writer);
            match res {
                Ok((w, _)) => {
                    std::io::Write::flush(&mut writer)?;
                    w
                }
                Err(e) => {
                    drop(writer);
                    let _ = fs::remove_file(&tmp_dest);
                    return Err(e);
                }
            }
        };
        if dest_path.exists() {
            let _ = fs::remove_file(&dest_path);
        }
        fs::rename(&tmp_dest, &dest_path)?;
        restored_files += 1;
        restored_bytes += written;
    }

    if restoring_to_work_dir {
        db.update_variant_active_version(
            &variant.id,
            Some(&version.id),
            version.pmx_stats.as_ref(),
            version.thumbnail_path.as_deref(),
        )?;
    }

    Ok(RestoreReport {
        version_id: version.id,
        version_label: version.version_label,
        target_dir: target_dir.to_string_lossy().to_string(),
        safety_backup_version_id,
        safety_backup_label,
        restored_files,
        restored_bytes,
    })
}

/// Pure metadata descriptor for verifying one archived file completely lock-free on disk.
#[derive(Debug, Clone)]
pub enum VerifyTarget {
    WholeBlob {
        file_hash: String,
        raw_size: u64,
        blob_hash: String,
        hint_compression: Option<CompressionKind>,
    },
    Chunked {
        file_hash: String,
        raw_size: u64,
        chunks: Vec<(u32, u64, u64, String, Option<CompressionKind>)>,
    },
}

/// Collects all verification targets purely from SQLite (0 disk I/O), so the caller can drop
/// the DB/engine mutex before streaming and re-hashing every object on disk.
pub fn snapshot_verify_targets(db: &VaultDb) -> VaultResult<Vec<VerifyTarget>> {
    let blobs = db.list_blobs()?;
    let layouts: HashMap<String, crate::models::FileLayoutRecord> = db
        .list_all_file_layouts()?
        .into_iter()
        .map(|l| (l.file_hash.clone(), l))
        .collect();
    let chunk_codecs: HashMap<String, CompressionKind> = db
        .list_chunks()?
        .into_iter()
        .map(|c| (c.chunk_hash, c.codec))
        .collect();

    let mut targets = Vec::with_capacity(blobs.len());
    for blob in blobs {
        if let Some(layout) = layouts.get(&blob.blake3_hash) {
            match layout.layout_kind {
                LayoutKind::WholeBlob => {
                    let blob_hash = layout
                        .legacy_blob_hash
                        .clone()
                        .unwrap_or_else(|| layout.file_hash.clone());
                    targets.push(VerifyTarget::WholeBlob {
                        file_hash: blob.blake3_hash,
                        raw_size: layout.raw_size,
                        blob_hash,
                        hint_compression: Some(blob.compression),
                    });
                }
                LayoutKind::Chunked => {
                    let chunk_refs = db.list_file_chunks(&blob.blake3_hash)?;
                    let chunks = chunk_refs
                        .into_iter()
                        .map(|cr| {
                            let hint = chunk_codecs.get(&cr.chunk_hash).copied();
                            (cr.ordinal, cr.offset, cr.raw_size, cr.chunk_hash, hint)
                        })
                        .collect();
                    targets.push(VerifyTarget::Chunked {
                        file_hash: blob.blake3_hash,
                        raw_size: layout.raw_size,
                        chunks,
                    });
                }
            }
        } else {
            let hash = blob.blake3_hash;
            targets.push(VerifyTarget::WholeBlob {
                file_hash: hash.clone(),
                raw_size: blob.raw_size,
                blob_hash: hash,
                hint_compression: Some(blob.compression),
            });
        }
    }
    Ok(targets)
}

/// Streams and BLAKE3-verifies every `VerifyTarget` on disk completely lock-free.
pub fn execute_verify_targets(cas: &CasStore, targets: Vec<VerifyTarget>) -> VaultVerifyReport {
    let mut checked_blobs: u64 = 0;
    let mut valid_blobs: u64 = 0;
    let mut missing_blobs = Vec::new();
    let mut corrupted_blobs = Vec::new();
    let mut total_bytes_verified: u64 = 0;

    for target in targets {
        checked_blobs += 1;
        match target {
            VerifyTarget::WholeBlob {
                file_hash,
                raw_size,
                blob_hash,
                hint_compression,
            } => {
                let resolved = hint_compression
                    .and_then(|comp| {
                        cas.blob_path(&blob_hash, comp)
                            .ok()
                            .filter(|p| p.is_file())
                            .map(|p| (p, comp))
                    })
                    .or_else(|| {
                        cas.locate_existing_blob(&blob_hash)
                            .ok()
                            .flatten()
                            .map(|(p, comp, _)| (p, comp))
                    });

                let Some((blob_path, compression)) = resolved else {
                    missing_blobs.push(blob_hash);
                    continue;
                };

                let handle =
                    ArchivedFileHandle::from_whole_blob(file_hash.clone(), raw_size, blob_path, compression);
                let mut sink = std::io::sink();
                match handle.stream_to_writer(&mut sink) {
                    Ok((bytes, _)) => {
                        valid_blobs += 1;
                        total_bytes_verified += bytes;
                    }
                    Err(VaultError::BlobMissing { hash, .. }) => {
                        missing_blobs.push(hash);
                    }
                    Err(err) => {
                        corrupted_blobs.push(CorruptedBlob {
                            blake3_hash: file_hash,
                            reason: err.to_string(),
                        });
                    }
                }
            }
            VerifyTarget::Chunked {
                file_hash,
                raw_size,
                chunks,
            } => {
                let mut resolved_slices = Vec::with_capacity(chunks.len());
                let mut expected_offset: u64 = 0;
                let mut failed = false;

                for (ordinal, offset, chunk_raw_size, chunk_hash, hint_codec) in chunks {
                    if offset != expected_offset {
                        corrupted_blobs.push(CorruptedBlob {
                            blake3_hash: file_hash.clone(),
                            reason: format!(
                                "Non-contiguous chunk offset {offset} (expected {expected_offset}) in file {file_hash}"
                            ),
                        });
                        failed = true;
                        break;
                    }
                    let located = hint_codec
                        .and_then(|codec| {
                            cas.chunk_path(&chunk_hash, codec)
                                .ok()
                                .filter(|p| p.is_file())
                                .map(|p| (p, codec))
                        })
                        .or_else(|| {
                            cas.locate_existing_chunk(&chunk_hash)
                                .ok()
                                .flatten()
                                .map(|(p, codec, _)| (p, codec))
                        });

                    let Some((path, codec)) = located else {
                        missing_blobs.push(chunk_hash);
                        failed = true;
                        break;
                    };

                    resolved_slices.push(ResolvedChunkSlice {
                        ordinal,
                        offset,
                        raw_size: chunk_raw_size,
                        chunk_hash,
                        path,
                        codec,
                    });
                    expected_offset += chunk_raw_size;
                }

                if failed {
                    continue;
                }
                if expected_offset != raw_size {
                    corrupted_blobs.push(CorruptedBlob {
                        blake3_hash: file_hash,
                        reason: format!(
                            "Chunk layout total size {expected_offset} != file raw_size {raw_size}"
                        ),
                    });
                    continue;
                }

                let handle = ArchivedFileHandle::from_resolved_chunks(
                    file_hash.clone(),
                    raw_size,
                    resolved_slices,
                );
                let mut sink = std::io::sink();
                match handle.stream_to_writer(&mut sink) {
                    Ok((bytes, _)) => {
                        valid_blobs += 1;
                        total_bytes_verified += bytes;
                    }
                    Err(VaultError::BlobMissing { hash, .. }) => {
                        missing_blobs.push(hash);
                    }
                    Err(err) => {
                        corrupted_blobs.push(CorruptedBlob {
                            blake3_hash: file_hash,
                            reason: err.to_string(),
                        });
                    }
                }
            }
        }
    }

    let ok = missing_blobs.is_empty() && corrupted_blobs.is_empty();
    VaultVerifyReport {
        ok,
        checked_blobs,
        valid_blobs,
        missing_blobs,
        corrupted_blobs,
        total_bytes_verified,
    }
}

/// Verifies every archived file (both WholeBlob and Chunked layouts) recorded in SQLite
/// by streaming & re-hashing its reconstructed payload from CAS.
pub fn verify_vault(db: &VaultDb, cas: &CasStore) -> VaultResult<VaultVerifyReport> {
    let targets = snapshot_verify_targets(db)?;
    Ok(execute_verify_targets(cas, targets))
}

/// Recomputes ref_counts and deletes unreferenced blobs from CAS and SQLite.
pub fn garbage_collect(db: &VaultDb, cas: &CasStore) -> VaultResult<GcReport> {
    let unreferenced = db.recompute_blob_ref_counts()?;
    let mut removed_blobs: u64 = 0;
    let mut reclaimed_bytes: u64 = 0;

    for blob in unreferenced {
        let _ = cas.delete_blob_file(&blob.blake3_hash, blob.compression)?;
        db.delete_blob_record(&blob.blake3_hash)?;
        removed_blobs += 1;
        reclaimed_bytes += blob.stored_size;
    }

    Ok(GcReport {
        removed_blobs,
        reclaimed_bytes,
    })
}
