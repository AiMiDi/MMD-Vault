use model_manager_lib::api_types::{BlobCheckRequest, BlobCheckResponse};
use scanner_pmx::pmx::parse_pmx_summary_file;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};
use vault_core::{
    normalize_rel_path, CasStore, FileRole, LibraryTree, PmxQuickStats, SourceType,
    SyncReceiveVersionPayload, SyncReceiveVersionResult, SyncVersionFilePayload,
};
use walkdir::WalkDir;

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

#[derive(Debug, Default)]
struct ImportStats {
    variants_processed: u64,
    versions_pushed: u64,
    versions_already_existed: u64,
    total_files_referenced: u64,
    blobs_uploaded: u64,
    blobs_skipped: u64,
    bytes_uploaded: u64,
    bytes_saved: u64,
    thumbnails_uploaded: u64,
    thumbnails_deferred: u64,
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "vault-importer — Chronological Version-Grouped Model Importer to ARM64 NAS\n\n\
             USAGE:\n  vault-importer [OPTIONS]\n\n\
             OPTIONS:\n  \
               --plan <PATH>               Path to version-import-plan.json\n  \
               --nas-url <URL>             Target NAS URL (default: http://127.0.0.1:17420)\n  \
               --api-token <TOKEN>         Optional NAS API token (or MODEL_VAULT_API_TOKEN)\n  \
               --core-only                 Skip optional=true craft variants\n  \
               --thumbs-local-dir <DIR>    Local dir holding generated variant thumbnails & manifest.json\n  \
               --thumbs-nas-dir <DIR>      Container path prefix for thumbnails (e.g. /data/models/_thumbnails)\n  \
               --dry-run                   Collect & hash only; do not push to NAS\n"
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
    let thumbs_local_dir = parse_flag(&args, "--thumbs-local-dir").map(PathBuf::from);
    let thumbs_nas_dir = parse_flag(&args, "--thumbs-nas-dir")
        .map(|s| s.trim_end_matches('/').to_string());

    let started = Instant::now();
    let plan_text = fs::read_to_string(&plan_path)
        .unwrap_or_else(|e| panic!("Failed to read plan file {plan_path}: {e}"));
    let plan: ImportPlan = serde_json::from_str(&plan_text)
        .unwrap_or_else(|e| panic!("Failed to parse plan JSON {plan_path}: {e}"));

    let thumb_manifest = load_thumbnail_manifest(thumbs_local_dir.as_deref());
    println!(
        "[importer] Loaded plan: {} | target={} | core_only={} | dry_run={} | thumbs_manifest_entries={}",
        plan_path,
        nas_url,
        core_only,
        dry_run,
        thumb_manifest.len()
    );

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()
        .expect("Failed to build HTTP client");

    if !dry_run {
        let health = client
            .get(format!("{nas_url}/api/health"))
            .send()
            .await
            .unwrap_or_else(|e| panic!("Cannot reach NAS at {nas_url}: {e}"));
        if !health.status().is_success() {
            panic!("NAS health check failed: HTTP {}", health.status());
        }
        println!("[importer] NAS health OK: {}", health.text().await.unwrap_or_default());
    }

    // In-memory caches across the entire import run to avoid re-hashing shared textures
    let mut local_hash_cache: HashMap<PathBuf, (String, u64, i64)> = HashMap::new();
    let mut known_on_nas: HashSet<String> = HashSet::new();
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

                    // Compute PMX quick stats from pmxHint (or largest non-Lite PMX)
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

                    // Hash all files (with cache)
                    let mut sync_files: Vec<SyncVersionFilePayload> =
                        Vec::with_capacity(collected.len());
                    let mut hash_to_source: HashMap<String, (PathBuf, u64)> = HashMap::new();

                    for cf in &collected {
                        let (hash, raw_size, mtime) =
                            if let Some(cached) = local_hash_cache.get(&cf.abs_path) {
                                cached.clone()
                            } else {
                                let (h, sz) = CasStore::hash_file(&cf.abs_path).unwrap_or_else(|e| {
                                    panic!("Failed hashing {}: {e}", cf.abs_path.display())
                                });
                                let mt = fs::metadata(&cf.abs_path)
                                    .ok()
                                    .and_then(|m| m.modified().ok())
                                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs() as i64)
                                    .unwrap_or(0);
                                local_hash_cache.insert(cf.abs_path.clone(), (h.clone(), sz, mt));
                                (h, sz, mt)
                            };

                        hash_to_source
                            .entry(hash.clone())
                            .or_insert_with(|| (cf.abs_path.clone(), raw_size));

                        sync_files.push(SyncVersionFilePayload {
                            rel_path: cf.rel_path.clone(),
                            abs_source_path: cf.abs_path.to_string_lossy().to_string(),
                            role: cf.role,
                            blake3_hash: hash,
                            raw_size,
                            mtime,
                        });
                    }

                    stats.total_files_referenced += sync_files.len() as u64;

                    if dry_run {
                        println!(
                            "  [dry-run] {} ({}) files={} unique_blobs={} pmx={}",
                            ver.label,
                            ver.timestamp,
                            sync_files.len(),
                            hash_to_source.len(),
                            pmx_stats.is_some()
                        );
                        prev_version_id = Some(version_id);
                        continue;
                    }

                    // Ask NAS only for hashes not yet confirmed in `known_on_nas`
                    let mut to_check: Vec<String> = Vec::new();
                    let mut ver_skipped_blobs: u64 = 0;
                    let mut ver_saved_bytes: u64 = 0;

                    for (h, (_path, sz)) in &hash_to_source {
                        if known_on_nas.contains(h) {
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
                            if let Some((_p, sz)) = hash_to_source.get(&h) {
                                ver_skipped_blobs += 1;
                                ver_saved_bytes += *sz;
                            }
                            known_on_nas.insert(h);
                        }
                        missing_on_nas = check_body.missing;
                    }

                    // Upload ONLY missing blobs sequentially (generous timeout for ARM64 Z2Pro)
                    let mut ver_uploaded_blobs: u64 = 0;
                    let mut ver_uploaded_bytes: u64 = 0;

                    for mh in missing_on_nas {
                        let h = mh.to_ascii_lowercase();
                        let (src_path, raw_size) = hash_to_source
                            .get(&h)
                            .expect("missing hash must be in map");
                        upload_blob_with_retry(
                            &client,
                            &nas_url,
                            api_token.as_deref(),
                            &h,
                            src_path,
                        )
                        .await;
                        known_on_nas.insert(h);
                        ver_uploaded_blobs += 1;
                        ver_uploaded_bytes += *raw_size;
                    }

                    stats.blobs_uploaded += ver_uploaded_blobs;
                    stats.blobs_skipped += ver_skipped_blobs;
                    stats.bytes_uploaded += ver_uploaded_bytes;
                    stats.bytes_saved += ver_saved_bytes;

                    // Commit version manifest to NAS
                    let payload = SyncReceiveVersionPayload {
                        character_name: ch.name.clone(),
                        character_notes: String::new(),
                        skin_name: sk.name.clone(),
                        skin_description: sk.description.clone(),
                        variant_name: var.name.clone(),
                        variant_work_dir: var.canonical_work_dir.clone(),
                        variant_tags: var.tags.clone(),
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
                        "  [{}] {} | files={} | uploaded={} ({:.2} MB) | dedup_skipped={} ({:.2} MB) | {}",
                        if recv.already_existed { "SKIP" } else { "PUSH" },
                        ver.label,
                        payload.files.len(),
                        ver_uploaded_blobs,
                        ver_uploaded_bytes as f64 / (1024.0 * 1024.0),
                        ver_skipped_blobs,
                        ver_saved_bytes as f64 / (1024.0 * 1024.0),
                        if ver.is_release { "RELEASE" } else { "dev" }
                    );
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
                                        "  [THUMB] NAS container does not yet expose PUT /api/variants/:id/thumbnail (pre-#52 image); staged at {:?}",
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
         Variants processed      : {}\n\
         Versions pushed (new)   : {}\n\
         Versions already on NAS : {}\n\
         Total files indexed     : {}\n\
         Blobs uploaded          : {} ({:.2} MB)\n\
         Blobs dedup-skipped     : {} ({:.2} MB saved over wire)\n\
         Thumbnails uploaded     : {} (deferred: {})",
        started.elapsed().as_secs_f64(),
        stats.variants_processed,
        stats.versions_pushed,
        stats.versions_already_existed,
        stats.total_files_referenced,
        stats.blobs_uploaded,
        stats.bytes_uploaded as f64 / (1024.0 * 1024.0),
        stats.blobs_skipped,
        stats.bytes_saved as f64 / (1024.0 * 1024.0),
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

async fn upload_blob_with_retry(
    client: &reqwest::Client,
    nas_url: &str,
    token: Option<&str>,
    hash: &str,
    src_path: &Path,
) {
    let data = fs::read(src_path)
        .unwrap_or_else(|e| panic!("Failed reading {}: {e}", src_path.display()));
    let mut last_err = String::new();
    for attempt in 1..=3 {
        let mut req = client
            .put(format!("{nas_url}/api/blobs/{hash}"))
            .header("Content-Type", "application/octet-stream")
            .body(data.clone());
        if let Some(tok) = token {
            req = req
                .header("X-Vault-Token", tok)
                .header("Authorization", format!("Bearer {tok}"));
        }
        match req.send().await {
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
        eprintln!(
            "    [retry {attempt}/3] PUT /api/blobs/{hash} ({}): {last_err}",
            src_path.display()
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    panic!(
        "Failed uploading blob {hash} from {} after 3 attempts: {last_err}",
        src_path.display()
    );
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
