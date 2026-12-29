use model_manager_lib::api_types::{BlobCheckRequest, BlobCheckResponse};
use scanner_pmx::pmx::parse_pmx_summary_file;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use vault_chunks::{
    chunk_file, classify_file, encode_raw_chunk, ChunkCodec, ChunkRef, ChunkStrategy,
    ChunkingConfig, EncodedChunk,
};
use vault_core::{
    normalize_rel_path, CasStore, FileRole, LibraryTree, PmxQuickStats, SourceType,
    SyncReceiveVersionPayload, SyncReceiveVersionResult, SyncVersionFilePayload,
};
use walkdir::WalkDir;

const DEFAULT_CONCURRENCY: usize = 4;
const DEFAULT_ZSTD_LEVEL: i32 = 3;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportPlan {
    characters: Vec<PlanCharacter>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanCharacter {
    name: String,
    #[serde(default)]
    skins: Vec<PlanSkin>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanSkin {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    variants: Vec<PlanVariant>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanVariant {
    name: String,
    #[serde(default)]
    canonical_work_dir: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    versions: Vec<PlanVersion>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanVersion {
    label: String,
    #[serde(default = "default_branch")]
    branch: String,
    #[serde(default)]
    timestamp: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    is_release: bool,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    pmx_hint: Option<String>,
    #[serde(default)]
    blend_hint: Option<String>,
}

fn default_branch() -> String {
    "main".to_string()
}

#[derive(Debug, Clone)]
struct CollectedFile {
    rel_path: String,
    abs_path: PathBuf,
    role: FileRole,
}

/// Lightweight per-file metadata cached across versions (0 payload bytes kept in RAM across versions).
#[derive(Debug, Clone)]
struct LocalFileMeta {
    file_hash: String,
    raw_size: u64,
    mtime: i64,
    is_chunked: bool,
    chunker_id: Option<String>,
    chunk_refs: Vec<ChunkRef>,
}

#[derive(Debug, Clone)]
enum UploadTask {
    Chunk {
        chunk: EncodedChunk,
    },
    WholeBlob {
        hash: String,
        abs_path: PathBuf,
        raw_size: u64,
        allow_zstd_codec: bool,
        zstd_level: i32,
    },
}

#[derive(Debug, Clone)]
struct UploadOutcome {
    raw_bytes: u64,
    wire_bytes: u64,
    used_zstd_codec: bool,
    hash: String,
    is_chunk: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncPrepareResp {
    #[serde(default)]
    existing_files: Vec<String>,
    #[serde(default)]
    missing_files: Vec<String>,
    #[serde(default)]
    existing_chunks: Vec<String>,
    #[serde(default)]
    missing_chunks: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncFinalizeResp {
    asset_id: String,
    #[serde(default)]
    idempotent_replay: bool,
}

#[derive(Debug, Default)]
struct ImportStats {
    variants_processed: u64,
    versions_pushed: u64,
    versions_already_existed: u64,
    total_files_referenced: u64,
    items_uploaded: u64,
    items_skipped: u64,
    raw_bytes_uploaded: u64,
    wire_bytes_uploaded: u64,
    zstd_codec_items: u64,
    bytes_saved_dedup: u64,
    thumbnails_uploaded: u64,
    thumbnails_deferred: u64,
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "vault-importer — Local-Compress & M3 Chunked Deduplicating Importer to ARM64 NAS\n\n\
             USAGE:\n  vault-importer [OPTIONS]\n\n\
             OPTIONS:\n  \
               --plan <PATH>               Path to version-import-plan.json\n  \
               --nas-url <URL>             Target NAS URL (default: http://127.0.0.1:17420)\n  \
               --api-token <TOKEN>         Optional NAS API token (or MODEL_VAULT_API_TOKEN)\n  \
               --chunked                   Force M3 local chunking + /api/v2/sync/* (default: auto via capabilities)\n  \
               --no-chunked                Force legacy v1 whole-blob sync (still uses local Zstd + 4-way concurrency)\n  \
               --concurrency <N>           Concurrent uploads (default: 4, range: 1..=16)\n  \
               --zstd-level <N>            Local PC Zstd compression level (default: 3, range: 1..=19)\n  \
               --core-only                 Skip optional=true craft variants\n  \
               --thumbs-local-dir <DIR>    Local dir holding generated variant thumbnails & manifest.json\n  \
               --thumbs-nas-dir <DIR>      Container path prefix for thumbnails (e.g. /data/models/_thumbnails)\n  \
               --dry-run                   Collect, hash & chunk locally only; do not push to NAS\n"
        );
        return;
    }

    let plan_path = parse_flag(&args, "--plan")
        .unwrap_or_else(|| r"F:\blender\model-manager\docs\version-import-plan.json".to_string());
    let nas_url = parse_flag(&args, "--nas-url")
        .or_else(|| std::env::var("MODEL_VAULT_API_URL").ok())
        .unwrap_or_else(|| "http://127.0.0.1:17420".to_string())
        .trim_end_matches('/')
        .to_string();
    let api_token = parse_flag(&args, "--api-token")
        .or_else(|| std::env::var("MODEL_VAULT_API_TOKEN").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let core_only = args.iter().any(|a| a == "--core-only");
    let dry_run = args.iter().any(|a| a == "--dry-run");
    let chunked_override = if args.iter().any(|a| a == "--no-chunked") {
        Some(false)
    } else if args.iter().any(|a| a == "--chunked") {
        Some(true)
    } else {
        None
    };
    let concurrency = parse_flag(&args, "--concurrency")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(DEFAULT_CONCURRENCY)
        .clamp(1, 16);
    let zstd_level = parse_flag(&args, "--zstd-level")
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(DEFAULT_ZSTD_LEVEL)
        .clamp(1, 19);
    let thumbs_local_dir = parse_flag(&args, "--thumbs-local-dir").map(PathBuf::from);
    let thumbs_nas_dir = parse_flag(&args, "--thumbs-nas-dir")
        .map(|s| s.trim_end_matches('/').to_string());

    let started = Instant::now();
    let plan_text = fs::read_to_string(&plan_path)
        .unwrap_or_else(|e| panic!("Failed to read plan file {plan_path}: {e}"));
    let plan: ImportPlan = serde_json::from_str(&plan_text)
        .unwrap_or_else(|e| panic!("Failed to parse plan JSON {plan_path}: {e}"));

    let thumb_manifest = load_thumbnail_manifest(thumbs_local_dir.as_deref());

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()
        .expect("Failed to build HTTP client");

    let mut remote_chunked_write = false;
    if !dry_run {
        let health = client
            .get(format!("{nas_url}/api/health"))
            .send()
            .await
            .unwrap_or_else(|e| panic!("Cannot reach NAS at {nas_url}: {e}"));
        if !health.status().is_success() {
            panic!("NAS health check failed: HTTP {}", health.status());
        }
        println!(
            "[importer] NAS health OK: {}",
            health.text().await.unwrap_or_default()
        );
        remote_chunked_write =
            probe_remote_chunked_write(&client, &nas_url, api_token.as_deref()).await;
    }

    let use_chunked = chunked_override.unwrap_or(if dry_run { true } else { remote_chunked_write });
    let use_zstd_codec = dry_run || remote_chunked_write || use_chunked;
    let mut chunk_cfg = ChunkingConfig::default();
    chunk_cfg.zstd_level = zstd_level;

    println!(
        "[importer] Loaded plan: {} | target={} | mode={} | local_zstd={} (L{}) | concurrency={} | core_only={} | dry_run={} | thumbs={}",
        plan_path,
        nas_url,
        if use_chunked { "M3-chunked" } else { "v1-whole-blob" },
        use_zstd_codec,
        zstd_level,
        concurrency,
        core_only,
        dry_run,
        thumb_manifest.len()
    );

    // Lightweight metadata-only cache across variants (ZERO payload bytes retained across versions)
    let mut local_meta_cache: HashMap<PathBuf, LocalFileMeta> = HashMap::new();
    let mut known_files_on_nas: HashSet<String> = HashSet::new();
    let mut known_chunks_on_nas: HashSet<String> = HashSet::new();
    let mut stats = ImportStats::default();
    let mut thumb_endpoint_supported = true;

    for ch in &plan.characters {
        for sk in &ch.skins {
            for var in &sk.variants {
                if core_only && var.optional {
                    continue;
                }
                stats.variants_processed += 1;
                let var_key = format!("{}/{}/{}", ch.name, sk.name, var.name);
                let thumb_filename = thumb_manifest.get(&var_key).cloned();
                let nas_thumb_path = match (&thumbs_nas_dir, &thumb_filename) {
                    (Some(nas_dir), Some(fname)) => Some(format!("{nas_dir}/{fname}")),
                    _ => None,
                };
                let local_thumb_path = match (&thumbs_local_dir, &thumb_filename) {
                    (Some(local_dir), Some(fname)) => {
                        let p = local_dir.join(fname);
                        if p.is_file() { Some(p) } else { None }
                    }
                    _ => None,
                };

                println!(
                    "\n=== [{}/{} -> {}] ({} versions, thumb={:?}) ===",
                    ch.name,
                    sk.name,
                    var.name,
                    var.versions.len(),
                    thumb_filename
                );

                let mut prev_version_id: Option<String> = None;
                let mut last_nas_variant_id: Option<String> = None;

                for ver in &var.versions {
                    let version_id = deterministic_version_uuid(
                        &ch.name,
                        &sk.name,
                        &var.name,
                        &ver.branch,
                        &ver.label,
                    );

                    let collected = collect_plan_version_files(ver);
                    if collected.is_empty() {
                        eprintln!(
                            "  [WARN] {} {} has 0 files across sources {:?}; skipping",
                            var.name, ver.label, ver.sources
                        );
                        continue;
                    }

                    // Compute PMX quick stats locally from pmxHint (or largest non-Lite PMX)
                    let pmx_stats = select_pmx_path(ver, &collected)
                        .and_then(|p| parse_pmx_summary_file(&p).ok())
                        .map(|s| PmxQuickStats {
                            vertex_count: s.stats.vertex_count as u64,
                            material_count: s.stats.material_count as u64,
                            bone_count: s.stats.bone_count as u64,
                            morph_count: s.stats.morph_count as u64,
                            rigid_body_count: s.stats.rigid_body_count as u64,
                            joint_count: s.stats.joint_count as u64,
                            texture_count: s.stats.texture_count as u64,
                        });

                    // Prepare local hashes + local M3 chunking (version-scoped encoded chunks released after each version!)
                    let mut version_files: Vec<(CollectedFile, LocalFileMeta)> =
                        Vec::with_capacity(collected.len());
                    let mut version_chunk_payloads: HashMap<String, EncodedChunk> = HashMap::new();
                    let mut chunk_source_files: HashMap<String, PathBuf> = HashMap::new();
                    let mut whole_hash_to_source: HashMap<String, (PathBuf, u64)> = HashMap::new();
                    let mut chunk_raw_sizes: HashMap<String, u64> = HashMap::new();

                    for cf in &collected {
                        let meta = if let Some(cached) = local_meta_cache.get(&cf.abs_path) {
                            cached.clone()
                        } else {
                            let (built_meta, encoded_chunks) = prepare_file_locally(
                                &cf.abs_path,
                                use_chunked,
                                &chunk_cfg,
                                &known_chunks_on_nas,
                            );
                            for ec in encoded_chunks {
                                version_chunk_payloads
                                    .entry(ec.chunk_hash.to_ascii_lowercase())
                                    .or_insert(ec);
                            }
                            local_meta_cache.insert(cf.abs_path.clone(), built_meta.clone());
                            built_meta
                        };

                        if meta.is_chunked {
                            for cr in &meta.chunk_refs {
                                let ch_lower = cr.chunk_hash.to_ascii_lowercase();
                                chunk_raw_sizes.entry(ch_lower.clone()).or_insert(cr.raw_size);
                                chunk_source_files
                                    .entry(ch_lower)
                                    .or_insert_with(|| cf.abs_path.clone());
                            }
                        } else {
                            whole_hash_to_source
                                .entry(meta.file_hash.clone())
                                .or_insert_with(|| (cf.abs_path.clone(), meta.raw_size));
                        }
                        version_files.push((cf.clone(), meta));
                    }

                    stats.total_files_referenced += version_files.len() as u64;

                    if dry_run {
                        let chunked_count = version_files.iter().filter(|(_, m)| m.is_chunked).count();
                        println!(
                            "  [dry-run] {} ({}) files={} chunked_files={} unique_chunks={} unique_blobs={} pmx={}",
                            ver.label,
                            ver.timestamp,
                            version_files.len(),
                            chunked_count,
                            chunk_raw_sizes.len(),
                            whole_hash_to_source.len(),
                            pmx_stats.is_some()
                        );
                        prev_version_id = Some(version_id);
                        continue;
                    }

                    if use_chunked {
                        // -------------------------------------------------------------
                        // M3 Chunked Local-Compress Path (/api/v2/sync/prepare -> 4-way PUT -> finalize)
                        // -------------------------------------------------------------
                        let mut prepare_files_json = Vec::new();
                        let mut ver_skipped_items: u64 = 0;
                        let mut ver_saved_bytes: u64 = 0;
                        let mut seen_whole_check: HashSet<String> = HashSet::new();
                        let mut seen_chunk_check: HashSet<String> = HashSet::new();

                        for (cf, meta) in &version_files {
                            if meta.is_chunked {
                                let mut uncached_chunks = Vec::new();
                                for cr in &meta.chunk_refs {
                                    let ch_l = cr.chunk_hash.to_ascii_lowercase();
                                    if !seen_chunk_check.insert(ch_l.clone()) {
                                        continue;
                                    }
                                    if known_chunks_on_nas.contains(&ch_l) {
                                        ver_skipped_items += 1;
                                        ver_saved_bytes += cr.raw_size;
                                    } else {
                                        uncached_chunks.push(ch_l);
                                    }
                                }
                                if !uncached_chunks.is_empty()
                                    || !known_files_on_nas.contains(&meta.file_hash)
                                {
                                    prepare_files_json.push(serde_json::json!({
                                        "relPath": cf.rel_path,
                                        "fileHash": meta.file_hash,
                                        "rawSize": meta.raw_size,
                                        "chunkHashes": uncached_chunks,
                                    }));
                                }
                            } else if seen_whole_check.insert(meta.file_hash.clone()) {
                                if known_files_on_nas.contains(&meta.file_hash) {
                                    ver_skipped_items += 1;
                                    ver_saved_bytes += meta.raw_size;
                                } else {
                                    prepare_files_json.push(serde_json::json!({
                                        "relPath": cf.rel_path,
                                        "fileHash": meta.file_hash,
                                        "rawSize": meta.raw_size,
                                        "chunkHashes": [],
                                    }));
                                }
                            }
                        }

                        let mut upload_tasks: Vec<UploadTask> = Vec::new();
                        let chunked_file_hash_set: HashSet<String> = version_files
                            .iter()
                            .filter(|(_, m)| m.is_chunked)
                            .map(|(_, m)| m.file_hash.clone())
                            .collect();

                        if !prepare_files_json.is_empty() {
                            let prep = sync_prepare_remote(
                                &client,
                                &nas_url,
                                api_token.as_deref(),
                                &ver.branch,
                                &prepare_files_json,
                            )
                            .await;

                            for ch in prep.existing_chunks {
                                let ch_l = ch.to_ascii_lowercase();
                                if known_chunks_on_nas.insert(ch_l.clone()) {
                                    ver_skipped_items += 1;
                                    ver_saved_bytes +=
                                        chunk_raw_sizes.get(&ch_l).copied().unwrap_or(0);
                                }
                            }
                            for fh in prep.existing_files {
                                let fh_l = fh.to_ascii_lowercase();
                                known_files_on_nas.insert(fh_l.clone());
                                if !chunked_file_hash_set.contains(&fh_l) {
                                    if let Some((_, sz)) = whole_hash_to_source.get(&fh_l) {
                                        ver_skipped_items += 1;
                                        ver_saved_bytes += *sz;
                                    }
                                }
                            }

                            // Lazily re-chunk any cached file if a missing chunk wasn't kept in memory
                            let mut rechuked_paths: HashSet<PathBuf> = HashSet::new();
                            for mh in &prep.missing_chunks {
                                let ch_l = mh.to_ascii_lowercase();
                                if !version_chunk_payloads.contains_key(&ch_l) {
                                    if let Some(src_path) = chunk_source_files.get(&ch_l) {
                                        if rechuked_paths.insert(src_path.clone()) {
                                            let res = chunk_file(src_path, &chunk_cfg)
                                                .unwrap_or_else(|e| {
                                                    panic!(
                                                        "Failed re-chunking {}: {e}",
                                                        src_path.display()
                                                    )
                                                });
                                            for ec in res.unique_chunks {
                                                version_chunk_payloads
                                                    .entry(ec.chunk_hash.to_ascii_lowercase())
                                                    .or_insert(ec);
                                            }
                                        }
                                    }
                                }
                            }

                            for mh in prep.missing_chunks {
                                let ch_l = mh.to_ascii_lowercase();
                                if let Some(ec) = version_chunk_payloads.remove(&ch_l) {
                                    upload_tasks.push(UploadTask::Chunk { chunk: ec });
                                } else {
                                    panic!("Missing encoded payload for chunk {ch_l}");
                                }
                            }

                            for mf in prep.missing_files {
                                let fh_l = mf.to_ascii_lowercase();
                                if chunked_file_hash_set.contains(&fh_l) {
                                    continue;
                                }
                                if let Some((src_path, raw_size)) = whole_hash_to_source.get(&fh_l) {
                                    upload_tasks.push(UploadTask::WholeBlob {
                                        hash: fh_l,
                                        abs_path: src_path.clone(),
                                        raw_size: *raw_size,
                                        allow_zstd_codec: use_zstd_codec,
                                        zstd_level,
                                    });
                                }
                            }
                        }

                        // Drop unneeded encoded chunks BEFORE uploading to minimize RAM
                        drop(version_chunk_payloads);

                        // 4-way concurrent upload of missing chunks & locally-Zstd-compressed whole blobs!
                        let outcomes = upload_tasks_concurrently(
                            &client,
                            &nas_url,
                            api_token.as_deref(),
                            upload_tasks,
                            concurrency,
                        )
                        .await;

                        let mut ver_uploaded_items: u64 = 0;
                        let mut ver_raw_uploaded: u64 = 0;
                        let mut ver_wire_uploaded: u64 = 0;
                        let mut ver_zstd_items: u64 = 0;

                        for out in outcomes {
                            if out.is_chunk {
                                known_chunks_on_nas.insert(out.hash);
                            } else {
                                known_files_on_nas.insert(out.hash);
                            }
                            ver_uploaded_items += 1;
                            ver_raw_uploaded += out.raw_bytes;
                            ver_wire_uploaded += out.wire_bytes;
                            if out.used_zstd_codec {
                                ver_zstd_items += 1;
                            }
                        }

                        for (_, meta) in &version_files {
                            known_files_on_nas.insert(meta.file_hash.clone());
                        }

                        stats.items_uploaded += ver_uploaded_items;
                        stats.items_skipped += ver_skipped_items;
                        stats.raw_bytes_uploaded += ver_raw_uploaded;
                        stats.wire_bytes_uploaded += ver_wire_uploaded;
                        stats.zstd_codec_items += ver_zstd_items;
                        stats.bytes_saved_dedup += ver_saved_bytes;

                        let finalize_files: Vec<serde_json::Value> = version_files
                            .iter()
                            .map(|(cf, meta)| {
                                let chunks_json: Vec<serde_json::Value> = meta
                                    .chunk_refs
                                    .iter()
                                    .map(|cr| {
                                        serde_json::json!({
                                            "ordinal": cr.ordinal,
                                            "offset": cr.offset,
                                            "chunkHash": cr.chunk_hash,
                                            "rawSize": cr.raw_size,
                                        })
                                    })
                                    .collect();
                                serde_json::json!({
                                    "relPath": cf.rel_path,
                                    "role": cf.role,
                                    "fileHash": meta.file_hash,
                                    "rawSize": meta.raw_size,
                                    "mtime": meta.mtime,
                                    "layoutKind": if meta.is_chunked { "chunked" } else { "whole_blob" },
                                    "chunkerId": meta.chunker_id,
                                    "chunks": chunks_json,
                                })
                            })
                            .collect();

                        let parent_ids: Vec<String> = prev_version_id.iter().cloned().collect();
                        let finalize_payload = serde_json::json!({
                            "characterName": ch.name,
                            "skinName": sk.name,
                            "variantName": var.name,
                            "variantWorkDir": var.canonical_work_dir,
                            "variantTags": var.tags,
                            "assetId": last_nas_variant_id,
                            "commitId": version_id,
                            "parentCommitIds": parent_ids,
                            "branchName": ver.branch,
                            "expectedHeadId": serde_json::Value::Null,
                            "idempotencyKey": format!("plan:{}:{}", var_key, ver.label),
                            "versionLabel": ver.label,
                            "message": ver.message,
                            "isRelease": ver.is_release,
                            "pmxStats": pmx_stats,
                            "thumbnailPath": nas_thumb_path,
                            "createdAt": parse_plan_timestamp(&ver.timestamp),
                            "files": finalize_files,
                        });

                        let fin = sync_finalize_remote(
                            &client,
                            &nas_url,
                            api_token.as_deref(),
                            &finalize_payload,
                        )
                        .await;

                        if fin.idempotent_replay {
                            stats.versions_already_existed += 1;
                        } else {
                            stats.versions_pushed += 1;
                        }
                        last_nas_variant_id = Some(fin.asset_id.clone());
                        prev_version_id = Some(version_id);

                        println!(
                            "  [{}] {} (M3) | files={} | up={} ({:.2} MB raw -> {:.2} MB wire, zstd={}) | dedup_skip={} ({:.2} MB) | {}",
                            if fin.idempotent_replay { "SKIP" } else { "PUSH" },
                            ver.label,
                            version_files.len(),
                            ver_uploaded_items,
                            ver_raw_uploaded as f64 / (1024.0 * 1024.0),
                            ver_wire_uploaded as f64 / (1024.0 * 1024.0),
                            ver_zstd_items,
                            ver_skipped_items,
                            ver_saved_bytes as f64 / (1024.0 * 1024.0),
                            if ver.is_release { "RELEASE" } else { "dev" }
                        );
                    } else {
                        // -------------------------------------------------------------
                        // Legacy v1 Whole-Blob Path (still 4-way concurrent + local Zstd!)
                        // -------------------------------------------------------------
                        let mut to_check: Vec<String> = Vec::new();
                        let mut ver_skipped_blobs: u64 = 0;
                        let mut ver_saved_bytes: u64 = 0;

                        for (h, (_path, sz)) in &whole_hash_to_source {
                            if known_files_on_nas.contains(h) {
                                ver_skipped_blobs += 1;
                                ver_saved_bytes += *sz;
                            } else {
                                to_check.push(h.clone());
                            }
                        }

                        let mut missing_on_nas: Vec<String> = Vec::new();
                        if !to_check.is_empty() {
                            let check_body = check_blobs_remote(
                                &client,
                                &nas_url,
                                api_token.as_deref(),
                                to_check,
                            )
                            .await;
                            for ex in check_body.existing {
                                let h = ex.to_ascii_lowercase();
                                if let Some((_p, sz)) = whole_hash_to_source.get(&h) {
                                    ver_skipped_blobs += 1;
                                    ver_saved_bytes += *sz;
                                }
                                known_files_on_nas.insert(h);
                            }
                            missing_on_nas = check_body.missing;
                        }

                        let upload_tasks: Vec<UploadTask> = missing_on_nas
                            .into_iter()
                            .map(|mh| {
                                let h = mh.to_ascii_lowercase();
                                let (src_path, raw_size) = whole_hash_to_source
                                    .get(&h)
                                    .expect("missing hash must be in map");
                                UploadTask::WholeBlob {
                                    hash: h,
                                    abs_path: src_path.clone(),
                                    raw_size: *raw_size,
                                    allow_zstd_codec: use_zstd_codec,
                                    zstd_level,
                                }
                            })
                            .collect();

                        let outcomes = upload_tasks_concurrently(
                            &client,
                            &nas_url,
                            api_token.as_deref(),
                            upload_tasks,
                            concurrency,
                        )
                        .await;

                        let mut ver_uploaded_blobs: u64 = 0;
                        let mut ver_raw_uploaded: u64 = 0;
                        let mut ver_wire_uploaded: u64 = 0;
                        let mut ver_zstd_items: u64 = 0;

                        for out in outcomes {
                            known_files_on_nas.insert(out.hash);
                            ver_uploaded_blobs += 1;
                            ver_raw_uploaded += out.raw_bytes;
                            ver_wire_uploaded += out.wire_bytes;
                            if out.used_zstd_codec {
                                ver_zstd_items += 1;
                            }
                        }

                        stats.items_uploaded += ver_uploaded_blobs;
                        stats.items_skipped += ver_skipped_blobs;
                        stats.raw_bytes_uploaded += ver_raw_uploaded;
                        stats.wire_bytes_uploaded += ver_wire_uploaded;
                        stats.zstd_codec_items += ver_zstd_items;
                        stats.bytes_saved_dedup += ver_saved_bytes;

                        let sync_files: Vec<SyncVersionFilePayload> = version_files
                            .iter()
                            .map(|(cf, meta)| SyncVersionFilePayload {
                                rel_path: cf.rel_path.clone(),
                                abs_source_path: cf.abs_path.to_string_lossy().to_string(),
                                role: cf.role,
                                blake3_hash: meta.file_hash.clone(),
                                raw_size: meta.raw_size,
                                mtime: meta.mtime,
                            })
                            .collect();

                        let payload = SyncReceiveVersionPayload {
                            character_name: ch.name.clone(),
                            character_notes: String::new(),
                            skin_name: sk.name.clone(),
                            skin_description: sk.description.clone(),
                            variant_name: var.name.clone(),
                            variant_work_dir: var.canonical_work_dir.clone(),
                            variant_tags: var.tags.clone(),
                            asset_kind: None,
                            thumbnail_path: nas_thumb_path.clone(),
                            version_id: version_id.clone(),
                            parent_version_id: prev_version_id.clone(),
                            branch_name: ver.branch.clone(),
                            version_label: ver.label.clone(),
                            message: ver.message.clone(),
                            is_release: ver.is_release,
                            source_type: SourceType::Import,
                            source_ref: Some(format!("plan:{}:{}", var_key, ver.label)),
                            pmx_stats,
                            created_at: parse_plan_timestamp(&ver.timestamp),
                            files: sync_files,
                        };

                        let recv = receive_version_remote(
                            &client,
                            &nas_url,
                            api_token.as_deref(),
                            &payload,
                        )
                        .await;

                        if recv.already_existed {
                            stats.versions_already_existed += 1;
                        } else {
                            stats.versions_pushed += 1;
                        }
                        last_nas_variant_id = Some(recv.variant_id.clone());
                        prev_version_id = Some(version_id);

                        println!(
                            "  [{}] {} (v1) | files={} | up={} ({:.2} MB raw -> {:.2} MB wire, zstd={}) | dedup_skip={} ({:.2} MB) | {}",
                            if recv.already_existed { "SKIP" } else { "PUSH" },
                            ver.label,
                            payload.files.len(),
                            ver_uploaded_blobs,
                            ver_raw_uploaded as f64 / (1024.0 * 1024.0),
                            ver_wire_uploaded as f64 / (1024.0 * 1024.0),
                            ver_zstd_items,
                            ver_skipped_blobs,
                            ver_saved_bytes as f64 / (1024.0 * 1024.0),
                            if ver.is_release { "RELEASE" } else { "dev" }
                        );
                    }
                }

                // Upload variant cover thumbnail if local PNG is ready & endpoint is available on NAS
                if !dry_run {
                    if let (Some(vid), Some(thumb_path)) = (&last_nas_variant_id, &local_thumb_path)
                    {
                        if thumb_endpoint_supported {
                            match try_upload_thumbnail(
                                &client,
                                &nas_url,
                                api_token.as_deref(),
                                vid,
                                thumb_path,
                            )
                            .await
                            {
                                ThumbUploadOutcome::Uploaded => {
                                    stats.thumbnails_uploaded += 1;
                                    println!("  [THUMB] Uploaded cover for {var_key}");
                                }
                                ThumbUploadOutcome::EndpointNotAvailable => {
                                    thumb_endpoint_supported = false;
                                    stats.thumbnails_deferred += 1;
                                    println!(
                                        "  [THUMB] NAS container does not yet expose PUT /api/variants/:id/thumbnail; staged at {:?}",
                                        nas_thumb_path
                                    );
                                }
                                ThumbUploadOutcome::Error(msg) => {
                                    stats.thumbnails_deferred += 1;
                                    eprintln!("  [THUMB WARN] {var_key}: {msg}");
                                }
                            }
                        } else {
                            stats.thumbnails_deferred += 1;
                        }
                    }
                }
            }
        }
    }

    println!(
        "\n=== IMPORT COMPLETE in {:.1}s ===\n\
         Mode                    : {} (local_zstd={}, concurrency={})\n\
         Variants processed      : {}\n\
         Versions pushed (new)   : {}\n\
         Versions already on NAS : {}\n\
         Total files indexed     : {}\n\
         Items uploaded          : {} ({:.2} MB raw -> {:.2} MB wire; {} sent with X-Vault-Codec: zstd)\n\
         Items dedup-skipped     : {} ({:.2} MB saved over wire)\n\
         Thumbnails uploaded     : {} (deferred: {})",
        started.elapsed().as_secs_f64(),
        if use_chunked { "M3-chunked" } else { "v1-whole-blob" },
        use_zstd_codec,
        concurrency,
        stats.variants_processed,
        stats.versions_pushed,
        stats.versions_already_existed,
        stats.total_files_referenced,
        stats.items_uploaded,
        stats.raw_bytes_uploaded as f64 / (1024.0 * 1024.0),
        stats.wire_bytes_uploaded as f64 / (1024.0 * 1024.0),
        stats.zstd_codec_items,
        stats.items_skipped,
        stats.bytes_saved_dedup as f64 / (1024.0 * 1024.0),
        stats.thumbnails_uploaded,
        stats.thumbnails_deferred,
    );

    if !dry_run {
        let mut req = client.get(format!("{nas_url}/api/library"));
        if let Some(tok) = api_token.as_deref() {
            req = req
                .header("X-Vault-Token", tok)
                .header("Authorization", format!("Bearer {tok}"));
        }
        if let Ok(resp) = req.send().await {
            if let Ok(tree) = resp.json::<LibraryTree>().await {
                let s = tree.stats;
                println!(
                    "\n=== LIVE NAS VAULT STATS ===\n\
                     Characters : {}\n\
                     Skins      : {}\n\
                     Variants   : {}\n\
                     Versions   : {}\n\
                     Blobs      : {}\n\
                     Logical    : {:.2} GB ({} bytes)\n\
                     Stored     : {:.2} GB ({} bytes)\n\
                     Saved      : {:.2} GB ({:.1}%)",
                    s.total_characters,
                    s.total_skins,
                    s.total_variants,
                    s.total_versions,
                    s.total_blobs,
                    s.total_logical_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    s.total_logical_bytes,
                    s.total_stored_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    s.total_stored_bytes,
                    s.saved_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    s.dedup_ratio * 100.0
                );
            }
        }
    }
}

/// Performs local PC hashing + M3 classification/chunking/Zstd compression for one file.
/// Returns lightweight `LocalFileMeta` and any non-cached encoded chunks for immediate upload.
fn prepare_file_locally(
    abs_path: &Path,
    use_chunked: bool,
    chunk_cfg: &ChunkingConfig,
    known_chunks_on_nas: &HashSet<String>,
) -> (LocalFileMeta, Vec<EncodedChunk>) {
    let meta_fs = fs::metadata(abs_path)
        .unwrap_or_else(|e| panic!("Failed reading metadata for {}: {e}", abs_path.display()));
    let raw_size = meta_fs.len();
    let mtime = meta_fs
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    if use_chunked && raw_size > 0 {
        let mut head = [0u8; 64];
        let head_len = File::open(abs_path)
            .and_then(|mut f| f.read(&mut head))
            .unwrap_or(0);
        let strategy = classify_file(abs_path, &head[..head_len], raw_size, chunk_cfg);
        if matches!(
            strategy,
            ChunkStrategy::ZstdFrameSplitter
                | ChunkStrategy::FastCdcZstd
                | ChunkStrategy::VmdFormatAware
        ) {
            let chunked = chunk_file(abs_path, chunk_cfg)
                .unwrap_or_else(|e| panic!("Failed chunking {}: {e}", abs_path.display()));
            if matches!(
                chunked.strategy,
                ChunkStrategy::ZstdFrameSplitter
                    | ChunkStrategy::FastCdcZstd
                    | ChunkStrategy::VmdFormatAware
            ) {
                let encoded: Vec<EncodedChunk> = chunked
                    .unique_chunks
                    .into_iter()
                    .filter(|ec| !known_chunks_on_nas.contains(&ec.chunk_hash.to_ascii_lowercase()))
                    .collect();
                let meta = LocalFileMeta {
                    file_hash: chunked.file_hash.to_ascii_lowercase(),
                    raw_size: chunked.raw_size,
                    mtime,
                    is_chunked: true,
                    chunker_id: Some(chunked.algorithm_id),
                    chunk_refs: chunked.refs,
                };
                return (meta, encoded);
            }
            // Fallback strategy became whole-file
            let meta = LocalFileMeta {
                file_hash: chunked.file_hash.to_ascii_lowercase(),
                raw_size: chunked.raw_size,
                mtime,
                is_chunked: false,
                chunker_id: None,
                chunk_refs: Vec::new(),
            };
            return (meta, Vec::new());
        }
    }

    let (hash, hashed_size) = CasStore::hash_file(abs_path)
        .unwrap_or_else(|e| panic!("Failed hashing {}: {e}", abs_path.display()));
    (
        LocalFileMeta {
            file_hash: hash.to_ascii_lowercase(),
            raw_size: hashed_size,
            mtime,
            is_chunked: false,
            chunker_id: None,
            chunk_refs: Vec::new(),
        },
        Vec::new(),
    )
}

async fn probe_remote_chunked_write(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
) -> bool {
    let mut req = client
        .get(format!("{nas_url}/api/v2/capabilities"))
        .timeout(Duration::from_secs(10));
    if let Some(tok) = token {
        req = req
            .header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"));
    }
    let Ok(resp) = req.send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(val) = resp.json::<serde_json::Value>().await else {
        return false;
    };
    val.get("chunkedWrite")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

async fn sync_prepare_remote(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
    branch_name: &str,
    files: &[serde_json::Value],
) -> SyncPrepareResp {
    let mut req = client
        .post(format!("{nas_url}/api/v2/sync/prepare"))
        .json(&serde_json::json!({
            "branchName": branch_name,
            "files": files,
        }));
    if let Some(tok) = token {
        req = req
            .header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"));
    }
    let resp = req
        .send()
        .await
        .unwrap_or_else(|e| panic!("POST /api/v2/sync/prepare failed: {e}"));
    if !resp.status().is_success() {
        panic!(
            "POST /api/v2/sync/prepare HTTP {}: {}",
            resp.status(),
            resp.text().await.unwrap_or_default()
        );
    }
    resp.json::<SyncPrepareResp>()
        .await
        .expect("Invalid SyncPrepareResp")
}

async fn sync_finalize_remote(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
    payload: &serde_json::Value,
) -> SyncFinalizeResp {
    let mut req = client
        .post(format!("{nas_url}/api/v2/sync/finalize"))
        .json(payload);
    if let Some(tok) = token {
        req = req
            .header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"));
    }
    let resp = req
        .send()
        .await
        .unwrap_or_else(|e| panic!("POST /api/v2/sync/finalize failed: {e}"));
    if !resp.status().is_success() {
        panic!(
            "POST /api/v2/sync/finalize HTTP {}: {}",
            resp.status(),
            resp.text().await.unwrap_or_default()
        );
    }
    resp.json::<SyncFinalizeResp>()
        .await
        .expect("Invalid SyncFinalizeResp")
}

async fn upload_tasks_concurrently(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
    tasks: Vec<UploadTask>,
    concurrency: usize,
) -> Vec<UploadOutcome> {
    if tasks.is_empty() {
        return Vec::new();
    }

    let sem = Arc::new(Semaphore::new(concurrency));
    let mut join_set: JoinSet<UploadOutcome> = JoinSet::new();

    for task in tasks {
        let permit = Arc::clone(&sem)
            .acquire_owned()
            .await
            .expect("upload semaphore closed");
        let cli = client.clone();
        let url_base = nas_url.to_string();
        let tok = token.map(ToOwned::to_owned);

        join_set.spawn(async move {
            let _permit = permit;
            match task {
                UploadTask::Chunk { chunk } => {
                    let hash = chunk.chunk_hash.to_ascii_lowercase();
                    let raw_bytes = chunk.raw_size;
                    let wire_bytes = chunk.payload.len() as u64;
                    let is_zstd = chunk.codec == ChunkCodec::Zstd;
                    let target_url = if is_zstd {
                        format!("{url_base}/api/v2/chunks/{hash}")
                    } else {
                        // Already raw/incompressible or pre-compressed .blend Zstd frame -> tell NAS ?raw=true (0 NAS CPU compression!)
                        format!("{url_base}/api/v2/chunks/{hash}?raw=true")
                    };

                    upload_bytes_with_retry(
                        &cli,
                        &target_url,
                        tok.as_deref(),
                        chunk.payload,
                        is_zstd,
                        raw_bytes,
                        &format!("chunk:{hash}"),
                    )
                    .await;

                    UploadOutcome {
                        raw_bytes,
                        wire_bytes,
                        used_zstd_codec: is_zstd,
                        hash,
                        is_chunk: true,
                    }
                }
                UploadTask::WholeBlob {
                    hash,
                    abs_path,
                    raw_size,
                    allow_zstd_codec,
                    zstd_level,
                } => {
                    let h_for_cpu = hash.clone();
                    let path_for_cpu = abs_path.clone();
                    // Read & locally Zstd-compress on PC blocking thread pool (0 NAS CPU compression!)
                    let (wire_payload, used_zstd, actual_raw) = tokio::task::spawn_blocking(move || {
                        let raw = fs::read(&path_for_cpu).unwrap_or_else(|e| {
                            panic!("Failed reading {}: {e}", path_for_cpu.display())
                        });
                        let rlen = raw.len() as u64;
                        if allow_zstd_codec
                            && !raw.is_empty()
                            && !CasStore::should_skip_compression(&path_for_cpu)
                        {
                            if let Ok(enc) = encode_raw_chunk(h_for_cpu, &raw, true, zstd_level) {
                                if enc.codec == ChunkCodec::Zstd {
                                    return (enc.payload, true, rlen);
                                }
                            }
                        }
                        (raw, false, rlen)
                    })
                    .await
                    .expect("local blob compression task panicked");

                    let wire_bytes = wire_payload.len() as u64;
                    let target_url = format!("{url_base}/api/blobs/{hash}");
                    upload_bytes_with_retry(
                        &cli,
                        &target_url,
                        tok.as_deref(),
                        wire_payload,
                        used_zstd,
                        actual_raw.max(raw_size),
                        &abs_path.display().to_string(),
                    )
                    .await;

                    UploadOutcome {
                        raw_bytes: actual_raw.max(raw_size),
                        wire_bytes,
                        used_zstd_codec: used_zstd,
                        hash,
                        is_chunk: false,
                    }
                }
            }
        });
    }

    let mut out = Vec::new();
    while let Some(res) = join_set.join_next().await {
        out.push(res.expect("upload worker panicked"));
    }
    out
}

async fn upload_bytes_with_retry(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
    body: Vec<u8>,
    zstd_codec: bool,
    raw_size: u64,
    label: &str,
) {
    let mut last_err = String::new();
    for attempt in 1..=3 {
        let mut req = client
            .put(url)
            .header("Content-Type", "application/octet-stream");
        if zstd_codec {
            req = req
                .header("X-Vault-Codec", "zstd")
                .header("X-Vault-Raw-Size", raw_size.to_string());
        }
        if let Some(tok) = token {
            req = req
                .header("X-Vault-Token", tok)
                .header("Authorization", format!("Bearer {tok}"));
        }
        match req.body(body.clone()).send().await {
            Ok(resp) if resp.status().is_success() => return,
            Ok(resp) => {
                let code = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                last_err = format!("HTTP {code}: {txt}");
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
        eprintln!("    [retry {attempt}/3] PUT {url} ({label}): {last_err}");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    panic!("Failed uploading {label} to {url} after 3 attempts: {last_err}");
}

enum ThumbUploadOutcome {
    Uploaded,
    EndpointNotAvailable,
    Error(String),
}

async fn try_upload_thumbnail(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
    variant_id: &str,
    png_path: &Path,
) -> ThumbUploadOutcome {
    let bytes = match fs::read(png_path) {
        Ok(b) => b,
        Err(e) => return ThumbUploadOutcome::Error(e.to_string()),
    };
    let mut req = client
        .put(format!("{nas_url}/api/variants/{variant_id}/thumbnail"))
        .header("Content-Type", "image/png")
        .body(bytes);
    if let Some(tok) = token {
        req = req
            .header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"));
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => ThumbUploadOutcome::Uploaded,
        Ok(resp) if resp.status().as_u16() == 404 || resp.status().as_u16() == 405 => {
            ThumbUploadOutcome::EndpointNotAvailable
        }
        Ok(resp) => ThumbUploadOutcome::Error(format!(
            "HTTP {}: {}",
            resp.status().as_u16(),
            resp.text().await.unwrap_or_default()
        )),
        Err(e) => ThumbUploadOutcome::Error(e.to_string()),
    }
}

async fn check_blobs_remote(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
    hashes: Vec<String>,
) -> BlobCheckResponse {
    let mut req = client
        .post(format!("{nas_url}/api/blobs/check"))
        .json(&BlobCheckRequest { hashes });
    if let Some(tok) = token {
        req = req
            .header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"));
    }
    let resp = req
        .send()
        .await
        .unwrap_or_else(|e| panic!("POST /api/blobs/check failed: {e}"));
    if !resp.status().is_success() {
        panic!(
            "POST /api/blobs/check HTTP {}: {}",
            resp.status(),
            resp.text().await.unwrap_or_default()
        );
    }
    resp.json::<BlobCheckResponse>()
        .await
        .expect("Invalid BlobCheckResponse")
}

async fn receive_version_remote(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
    payload: &SyncReceiveVersionPayload,
) -> SyncReceiveVersionResult {
    let mut req = client
        .post(format!("{nas_url}/api/sync/receive-version"))
        .json(payload);
    if let Some(tok) = token {
        req = req
            .header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"));
    }
    let resp = req
        .send()
        .await
        .unwrap_or_else(|e| panic!("POST /api/sync/receive-version failed: {e}"));
    if !resp.status().is_success() {
        panic!(
            "POST /api/sync/receive-version HTTP {}: {}",
            resp.status(),
            resp.text().await.unwrap_or_default()
        );
    }
    resp.json::<SyncReceiveVersionResult>()
        .await
        .expect("Invalid SyncReceiveVersionResult")
}

fn load_thumbnail_manifest(dir: Option<&Path>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(d) = dir else { return map };
    let manifest_path = d.join("manifest.json");
    let Ok(text) = fs::read_to_string(&manifest_path) else {
        return map;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
        return map;
    };

    // Support either flat `{ "char/skin/var": "file.png" }` or nested `{ "thumbnails": { ... } }` or `{ "char/skin/var": { "filename": "file.png" } }`
    let obj = val
        .get("thumbnails")
        .and_then(|v| v.as_object())
        .or_else(|| val.as_object());

    if let Some(entries) = obj {
        for (k, v) in entries {
            if let Some(s) = v.as_str() {
                let fname = Path::new(s)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| s.to_string());
                map.insert(k.clone(), fname);
            } else if let Some(inner) = v.as_object() {
                let fname_opt = inner
                    .get("filename")
                    .or_else(|| inner.get("file"))
                    .or_else(|| inner.get("fileName"))
                    .and_then(|x| x.as_str())
                    .map(ToOwned::to_owned)
                    .or_else(|| {
                        inner
                            .get("localPath")
                            .or_else(|| inner.get("nasPath"))
                            .and_then(|x| x.as_str())
                            .and_then(|p| Path::new(p).file_name())
                            .map(|n| n.to_string_lossy().to_string())
                    });
                if let Some(fname) = fname_opt {
                    map.insert(k.clone(), fname);
                }
            }
        }
    }
    map
}

fn deterministic_version_uuid(
    character: &str,
    skin: &str,
    variant: &str,
    branch: &str,
    label: &str,
) -> String {
    let key = format!("mmd-vault-plan-v1|{character}|{skin}|{variant}|{branch}|{label}");
    let hex = CasStore::hash_bytes(key.as_bytes());
    format!(
        "{}-{}-5{}-8{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

fn parse_plan_timestamp(ts: &str) -> Option<String> {
    let t = ts.trim();
    if t.is_empty() {
        return None;
    }
    if t.contains('T') {
        return Some(t.to_string());
    }
    // Convert "YYYY-MM-DD HH:MM" or "YYYY-MM-DD HH:MM:SS" -> RFC3339 +08:00
    let parts: Vec<&str> = t.split_whitespace().collect();
    if parts.len() == 2 {
        let time_part = if parts[1].len() == 5 {
            format!("{}:00", parts[1])
        } else {
            parts[1].to_string()
        };
        return Some(format!("{}T{}+08:00", parts[0], time_part));
    }
    None
}

fn is_ignored_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git"
            | "__pycache__"
            | "node_modules"
            | "制作记录"
            | "08_制作记录"
            | "19_pmx制作"
            | "21_pmx制作"
            | "20_整套复查"
            | "换底工具"
            | "三视图分幅"
    ) || lower.ends_with("_history")
        || lower.ends_with("参考")
        || lower.ends_with("压缩包")
        || lower.ends_with("分包")
        || lower.ends_with("归档")
        || lower.ends_with("_实测")
        || lower.ends_with("_复测")
        || lower.starts_with(".savepoints")
}

fn is_ignored_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(".tmp-")
        || lower.starts_with(".restore-tmp-")
        || lower.ends_with(".npz")
        || lower.ends_with(".npy")
        || lower.ends_with(".blend1")
        || lower.ends_with(".blend2")
        || lower.ends_with(".tmp")
        || lower.ends_with(".log")
        || lower.ends_with(".zip")
        || lower.ends_with(".7z")
        || lower.ends_with(".rar")
}

fn is_companion_subdir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "tex"
            | "tex_local"
            | "cel"
            | "pmx"
            | "preview"
            | "check"
            | "预览"
            | "验证"
            | "演示"
            | "pbr"
            | "pbr_4k"
    ) || lower.contains("md外衫")
        || lower.contains("试穿动作")
        || lower.contains("贴图")
}

fn collect_plan_version_files(ver: &PlanVersion) -> Vec<CollectedFile> {
    let mut by_rel_ci: BTreeMap<String, CollectedFile> = BTreeMap::new();

    let pmx_hint_path = ver.pmx_hint.as_deref().map(PathBuf::from);
    let blend_hint_path = ver.blend_hint.as_deref().map(PathBuf::from);

    for src_str in &ver.sources {
        let src = PathBuf::from(src_str);
        if !src.exists() {
            eprintln!("    [WARN] Missing plan source path: {src_str}");
            continue;
        }

        if src.is_file() {
            let fname = match src.file_name().and_then(|n| n.to_str()) {
                Some(n) if !is_ignored_file_name(n) => n.to_string(),
                _ => continue,
            };
            if let Ok(rel) = normalize_rel_path(&fname) {
                let key = rel.to_ascii_lowercase();
                by_rel_ci.entry(key).or_insert_with(|| CollectedFile {
                    role: classify_role(&src, &rel),
                    rel_path: rel,
                    abs_path: src.clone(),
                });
            }
            continue;
        }

        if src.is_dir() {
            let dir_name = src
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let contains_primary = pmx_hint_path
                .as_ref()
                .map(|h| h.starts_with(&src))
                .unwrap_or(false)
                || blend_hint_path
                    .as_ref()
                    .map(|h| h.starts_with(&src))
                    .unwrap_or(false);

            // Prefix companion subdirs (e.g. `tex/`, `03_MD外衫/`, `05_试穿动作/`) so PMX relative texture paths & asset organization stay intact!
            let use_prefix = is_companion_subdir_name(dir_name)
                || (!contains_primary && ver.sources.iter().filter(|s| Path::new(s).is_dir()).count() > 1);

            for entry in WalkDir::new(&src)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    if e.path() == src {
                        return true;
                    }
                    if e.file_type().is_dir() {
                        if let Some(n) = e.file_name().to_str() {
                            return !is_ignored_dir_name(n);
                        }
                    }
                    true
                })
            {
                let Ok(entry) = entry else { continue };
                if !entry.file_type().is_file() {
                    continue;
                }
                let p = entry.path();
                let fname = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if is_ignored_file_name(fname) {
                    continue;
                }
                let Ok(sub_rel) = p.strip_prefix(&src) else {
                    continue;
                };
                let raw_rel = if use_prefix && !dir_name.is_empty() {
                    format!("{dir_name}/{}", sub_rel.to_string_lossy())
                } else {
                    sub_rel.to_string_lossy().to_string()
                };
                let Ok(rel) = normalize_rel_path(&raw_rel) else {
                    continue;
                };
                let key = rel.to_ascii_lowercase();
                by_rel_ci.entry(key).or_insert_with(|| CollectedFile {
                    role: classify_role(p, &rel),
                    rel_path: rel,
                    abs_path: p.to_path_buf(),
                });
            }
        }
    }

    by_rel_ci.into_values().collect()
}

fn classify_role(path: &Path, rel_path: &str) -> FileRole {
    let lower = rel_path.to_ascii_lowercase();
    let in_tex = lower.starts_with("tex/")
        || lower.contains("/tex/")
        || lower.starts_with("tex_local/")
        || lower.contains("/tex_local/")
        || lower.starts_with("cel/")
        || lower.contains("/cel/");
    let in_preview = lower.starts_with("preview/")
        || lower.contains("/preview/")
        || lower.starts_with("预览/")
        || lower.contains("/预览/")
        || lower.starts_with("验证/")
        || lower.contains("/验证/");
    let base = FileRole::classify_path(path);
    if in_tex && base == FileRole::Thumbnail {
        return FileRole::Texture;
    }
    if in_preview && base == FileRole::Texture {
        return FileRole::Thumbnail;
    }
    base
}

fn select_pmx_path(ver: &PlanVersion, files: &[CollectedFile]) -> Option<PathBuf> {
    if let Some(ref hint) = ver.pmx_hint {
        let p = PathBuf::from(hint);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut pmx_files: Vec<&CollectedFile> = files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .collect();
    if pmx_files.is_empty() {
        return None;
    }
    pmx_files.sort_by_key(|f| {
        let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
        let sz = fs::metadata(&f.abs_path).map(|m| m.len()).unwrap_or(0);
        (if is_lite { 0 } else { 1 }, sz)
    });
    pmx_files.last().map(|f| f.abs_path.clone())
}

fn parse_flag(args: &[String], flag: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().cloned();
        }
        if let Some(rest) = arg.strip_prefix(&format!("{flag}=")) {
            return Some(rest.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use model_manager_lib::http_server;
    use model_manager_lib::service::AppState;
    use tempfile::TempDir;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn local_m3_chunked_and_zstd_codec_importer_roundtrip_and_dedup() {
        let tmp = TempDir::new().unwrap();
        let nas_vault = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        let src_v1 = tmp.path().join("src_v1");
        let src_v2 = tmp.path().join("src_v2");
        fs::create_dir_all(&nas_ws).unwrap();
        fs::create_dir_all(src_v1.join("TEX")).unwrap();
        fs::create_dir_all(src_v2.join("TEX")).unwrap();

        // Semi-compressible 3 MiB .pmx with deterministic structure so FastCDC produces multiple
        // chunks (max chunk size 2 MiB) AND local Zstd compresses every chunk strongly!
        let mut big_pmx_v1 = vec![0u8; 3 * 1024 * 1024];
        big_pmx_v1[0..4].copy_from_slice(b"PMX ");
        let mut state: u64 = 0x1234_5678_9abc_def0;
        for block in big_pmx_v1[4..].chunks_mut(128) {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let tag = (state >> 32) as u32;
            let tb = tag.to_le_bytes();
            // Mix pseudo-random prefix (for FastCDC Gear-hash cut points) + compressible tail (for Zstd)
            for (i, b) in block.iter_mut().enumerate() {
                *b = if i < 16 { tb[i % 4] ^ (i as u8) } else { 0x41u8.wrapping_add((i % 5) as u8) };
            }
        }
        let mut big_pmx_v2 = big_pmx_v1.clone();
        // Mutate only last 16 KiB so all earlier FastCDC chunks dedup on v1.1!
        let tail_start = big_pmx_v2.len() - 16 * 1024;
        for b in &mut big_pmx_v2[tail_start..] {
            *b ^= 0x5Au8;
        }
        // Small compressible text file triggers WholeBlob + local Zstd (`X-Vault-Codec: zstd`)!
        let readme = "MMD Vault Local Compression Test ".repeat(2048);

        fs::write(src_v1.join("hero.pmx"), &big_pmx_v1).unwrap();
        fs::write(src_v1.join("README.txt"), &readme).unwrap();
        fs::write(src_v2.join("hero.pmx"), &big_pmx_v2).unwrap();
        fs::write(src_v2.join("README.txt"), &readme).unwrap();

        let nas_state = Arc::new(
            AppState::initialize_with_options(Some(&nas_vault), Some(&nas_ws), None, "docker")
                .unwrap(),
        );
        let router = http_server::build_router(Arc::clone(&nas_state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let nas_url = format!("http://{addr}");
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let client = reqwest::Client::new();
        assert!(probe_remote_chunked_write(&client, &nas_url, None).await);

        let chunk_cfg = ChunkingConfig::default();
        let known_chunks = HashSet::new();
        let (meta_pmx_v1, chunks_v1) =
            prepare_file_locally(&src_v1.join("hero.pmx"), true, &chunk_cfg, &known_chunks);
        assert!(meta_pmx_v1.is_chunked);
        assert!(!chunks_v1.is_empty());
        assert!(
            chunks_v1.iter().any(|c| c.codec == ChunkCodec::Zstd),
            "Expected FastCdcZstd chunks to be locally Zstd-compressed on PC!"
        );

        let (meta_readme, _) =
            prepare_file_locally(&src_v1.join("README.txt"), true, &chunk_cfg, &known_chunks);
        assert!(!meta_readme.is_chunked);

        let mut tasks: Vec<UploadTask> = chunks_v1
            .into_iter()
            .map(|c| UploadTask::Chunk { chunk: c })
            .collect();
        tasks.push(UploadTask::WholeBlob {
            hash: meta_readme.file_hash.clone(),
            abs_path: src_v1.join("README.txt"),
            raw_size: meta_readme.raw_size,
            allow_zstd_codec: true,
            zstd_level: 3,
        });

        let outcomes = upload_tasks_concurrently(&client, &nas_url, None, tasks, 4).await;
        assert!(
            outcomes.iter().all(|o| o.used_zstd_codec),
            "Expected both FastCDC chunks and compressible README blob to upload via X-Vault-Codec: zstd"
        );
        assert!(
            outcomes.iter().all(|o| o.wire_bytes < o.raw_bytes),
            "Expected wire bytes to be significantly smaller than raw bytes via local Zstd!"
        );

        // Finalize v1.0 on NAS
        let v1_id = deterministic_version_uuid("TestChar", "Default", "Main", "main", "v1.0");
        let fin_v1 = sync_finalize_remote(
            &client,
            &nas_url,
            None,
            &serde_json::json!({
                "characterName": "TestChar",
                "skinName": "Default",
                "variantName": "Main",
                "variantWorkDir": "synced/TestChar",
                "variantTags": ["local-zstd"],
                "commitId": v1_id,
                "parentCommitIds": [],
                "branchName": "main",
                "versionLabel": "v1.0",
                "message": "v1 local zstd",
                "isRelease": false,
                "files": [
                    {
                        "relPath": "hero.pmx",
                        "role": "pmx",
                        "fileHash": meta_pmx_v1.file_hash,
                        "rawSize": meta_pmx_v1.raw_size,
                        "mtime": meta_pmx_v1.mtime,
                        "layoutKind": "chunked",
                        "chunkerId": meta_pmx_v1.chunker_id,
                        "chunks": meta_pmx_v1.chunk_refs.iter().map(|cr| serde_json::json!({
                            "ordinal": cr.ordinal,
                            "offset": cr.offset,
                            "chunkHash": cr.chunk_hash,
                            "rawSize": cr.raw_size,
                        })).collect::<Vec<_>>()
                    },
                    {
                        "relPath": "README.txt",
                        "role": "other",
                        "fileHash": meta_readme.file_hash,
                        "rawSize": meta_readme.raw_size,
                        "mtime": meta_readme.mtime,
                        "layoutKind": "whole_blob",
                        "chunks": []
                    }
                ]
            }),
        )
        .await;
        assert!(!fin_v1.idempotent_replay);

        // Prepare v1.1 -> NAS reports shared chunks & README as existing (dedup!)
        let (meta_pmx_v2, _) =
            prepare_file_locally(&src_v2.join("hero.pmx"), true, &chunk_cfg, &known_chunks);
        let prep_v2 = sync_prepare_remote(
            &client,
            &nas_url,
            None,
            "main",
            &[
                serde_json::json!({
                    "relPath": "hero.pmx",
                    "fileHash": meta_pmx_v2.file_hash,
                    "rawSize": meta_pmx_v2.raw_size,
                    "chunkHashes": meta_pmx_v2.chunk_refs.iter().map(|c| c.chunk_hash.clone()).collect::<Vec<_>>(),
                }),
                serde_json::json!({
                    "relPath": "README.txt",
                    "fileHash": meta_readme.file_hash,
                    "rawSize": meta_readme.raw_size,
                    "chunkHashes": [],
                }),
            ],
        )
        .await;
        assert!(
            !prep_v2.existing_chunks.is_empty(),
            "Expected shared FastCDC chunks to dedup on v1.1!"
        );
        assert!(prep_v2.existing_files.contains(&meta_readme.file_hash));

        // Verify NAS stored exact original bytes for both chunked PMX and zstd README!
        assert_eq!(
            nas_state
                .read_archived_file_bytes_v2(&meta_pmx_v1.file_hash)
                .unwrap(),
            big_pmx_v1
        );
        assert_eq!(
            nas_state.read_blob_bytes(&meta_readme.file_hash).unwrap(),
            readme.as_bytes()
        );

        server_task.abort();
    }
}
